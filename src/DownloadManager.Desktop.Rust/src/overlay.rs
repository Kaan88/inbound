//! Alternative B popups. The shell owns dispatch and the frozen deletion targets.
use crate::field_input::FieldInput;
use crate::list::{COLUMNS, List};
use mdshared_ui::{
    gfx::{
        Face::{Semibold, Ui},
        Painter, Rect, Rgb, Shade, mix,
    },
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldArea, FieldColors, FieldHit, FieldOutcome, TextField},
    theme::{DARK, LIGHT},
};
use serde_json::Value;

mod menu;

type Command = (&'static str, &'static str, &'static str);
const JOBS: &[Command] = &[
    ("open", "Open", "Enter"),
    ("torrent.openJob", "Open as Torrent…", ""),
    ("inspector.folder", "Open folder", ""),
    ("inspector.float", "Pop out progress", "P"),
    ("resume", "Resume", ""),
    ("stop", "Stop", ""),
    ("inspector.retry", "Retry", ""),
    ("inspector.refreshUrl", "Refresh download address…", ""),
    ("properties", "Properties…", ""),
    ("columns", "Choose list columns…", ""),
    ("catalog.show", "Show in My TorBox", ""),
    ("moveRename", "Move or rename…", ""),
    ("redownload", "Redownload…", ""),
    ("group", "Group into package…", ""),
    ("ungroup", "Remove from package…", ""),
    ("renamePackage", "Rename package…", ""),
    ("changeCategory", "Change category…", ""),
    ("priority", "Set priority…", ""),
    ("assignQueue", "Move to queue…", ""),
    ("detachQueue", "Remove from queue…", ""),
    ("archive.selected", "Extract selected", ""),
    ("archive.passwordSelected", "Set archive password…", ""),
    ("delete", "Delete…", "Delete"),
];
const QUEUE_MENU: &[Command] = &[("scheduler", "Scheduler…", ""), ("queues", "Queues…", "")];
const PALETTE_ROW: f32 = 34.;
const PALETTE_ROWS: f32 = 12.;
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
    ("limit", "Download limits…", "Throttle"),
    ("stop-all", "Stop All", "Downloads"),
    ("inspector.float", "Pop out progress", "P"),
    #[cfg(windows)]
    ("material.mica", "Use Mica window backdrop", "Appearance"),
    #[cfg(windows)]
    (
        "material.acrylic",
        "Use Acrylic window backdrop",
        "Appearance",
    ),
    ("delete-completed", "Delete Completed…", "Downloads"),
    ("archive.file", "Extract archive…", "Downloads"),
    (
        "archive.passwordSelected",
        "Set archive password…",
        "Downloads",
    ),
    ("archive.selected", "Extract selected", "Downloads"),
];

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Kind {
    #[default]
    Closed,
    Menu,
    Palette,
    Columns,
    Limit,
    LimitEdit,
    Jobs,
    Delete,
    CancelPackage,
    CancelJob,
    CancelTorrent,
    DiscardOptions,
}

impl Kind {
    fn command_list(self) -> bool {
        matches!(self, Self::Jobs | Self::Palette | Self::Menu)
    }

    fn confirmation(self) -> bool {
        matches!(
            self,
            Self::Delete
                | Self::CancelPackage
                | Self::CancelJob
                | Self::CancelTorrent
                | Self::DiscardOptions
        )
    }
}

// Use the same live gates as dispatch. Add requires only a connection;
// Properties requires one focused job, and archive.file requires archive support.
fn disabled_reason(id: &str, enabled: &dyn Fn(&str) -> bool) -> &'static str {
    match id {
        "browser.repair" => "Repair requires a detected problem and no repair in progress.",
        "exit" => "Wait for pending changes or browser repair to finish.",
        _ if !enabled("add") => "Connect to a Host to use this command.",
        "stop-all" => "No downloads can be paused.",
        "delete-completed" => "There are no completed downloads.",
        "resume" => "Select a download that can resume.",
        "stop" => "Select a download that can be paused.",
        "open" => "Select one completed download whose file was kept.",
        "torrent.openJob" => "Select one completed local .torrent file ready to open.",
        "inspector.retry" => "Select one failed download.",
        "inspector.refreshUrl" => "Select one non-torrent download without a remote source.",
        "catalog.show" if enabled("torbox") => "Select files from a single TorBox item.",
        "catalog.show" | "torbox" | "torbox-hosters" | "container-import" => {
            "This Host does not support remote providers."
        }
        "moveRename" if enabled("properties") => "This Host does not support guarded moves.",
        "moveRename" | "redownload" | "inspector.folder" | "properties" => {
            "Select and focus a single download."
        }
        "archive.selected" if enabled("archive.file") => "Select a download to extract.",
        "archive.passwordSelected" => "Select an editable archive or package on a supported Host.",
        "archive.file" | "archive.selected" => "This Host does not support archive extraction.",
        "update" => "This Host does not support update checks.",
        "remotes" | "nav:sites-home" | "sites-add" | "nav:sites-transfers" => {
            "This Host does not support Remote Files."
        }
        _ if id.starts_with("quickQueue:") => "Queue control is unavailable right now.",
        "clean-orphans" if enabled("export-list") => "This Host does not support guarded cleanup.",
        "clean-orphans" | "export-list" | "import-list" | "browser.diagnostics" => {
            "Connect to the local Windows Host."
        }
        _ if id.starts_with("limit:meeting:") => {
            "Meeting mode changed or is updating. Reopen the menu."
        }
        "limit" | "limit:10" => {
            "Requires current, writable Host settings and no pending limit change."
        }
        _ => "Select at least one download.",
    }
}

struct Row {
    id: String,
    label: String,
    hint: String,
    active: bool,
    menu: Option<menu::Meta>,
}

pub(crate) struct LimitSpec {
    pub prefix: &'static str,
    pub key: &'static str,
    pub title: &'static str,
    pub presets: &'static [u64],
    pub range: &'static str,
}

pub(crate) const LIMITS: &[LimitSpec] = &[
    LimitSpec {
        prefix: "limit",
        key: "globalSpeedLimitBytesPerSecond",
        title: "Global speed limit",
        presets: &[0, 1, 2, 5, 10, 20, 25, 30, 50, 70, 100, 200, 500],
        range: "0.1–100000 MB/s",
    },
    LimitSpec {
        prefix: "limit:downloads",
        key: "maxConcurrentDownloads",
        title: "Simultaneous downloads",
        presets: &[1, 2, 3, 4, 5, 6, 8, 10, 12, 16],
        range: "Whole number · 1–16",
    },
    LimitSpec {
        prefix: "limit:server",
        key: "maxConnectionsPerHost",
        title: "Connections per server",
        presets: &[1, 2, 4, 8, 16, 32, 64],
        range: "Whole number · 1–64",
    },
    LimitSpec {
        prefix: "limit:download",
        key: "defaultConnections",
        title: "Connections per download",
        presets: &[1, 2, 4, 6, 8, 12, 16, 24, 32],
        range: "Whole number · 1–32",
    },
];

impl LimitSpec {
    pub fn speed(&self) -> bool {
        self.prefix == "limit"
    }
}

#[derive(Default)]
pub struct Overlay {
    kind: Kind,
    queues: Vec<crate::queues::Shortcut>,
    options_switch: Option<(String, Option<Value>)>,
    rows: Vec<Row>,
    query: TextField,
    editor: FieldInput,
    field_area: Option<FieldArea>,
    caret: Option<Rect>,
    focus: usize,
    keyboard: bool,
    pointer: Option<(f32, f32)>,
    scroll: f32,
    bar: crate::scrollbar::Bar,
    bar_max: f32,
    bar_page: f32,
    reveal: bool,
    files: bool,
    completed_only: bool,
    pub(crate) strip_only: bool,
    queue_menu: bool,
    summary: Option<(usize, String, String)>,
    limit_x: Option<f32>,
    limit_spec: Option<&'static LimitSpec>,
    limit_original: Option<u64>,
    limit_error: bool,
    checked: Option<usize>,
    anchor: (f32, f32),
    column_anchor: Option<(f32, f32)>,
    tab: Option<Rect>,
    limit_title: String,
    glass: MenuSurface,
    entrance: Option<f32>,
    menu_bounds: Option<Rect>,
}

#[derive(Default)]
pub(crate) struct MenuSurface(Option<(Rect, bool, mdshared_ui::menu::Menu<()>)>);
impl MenuSurface {
    pub(crate) fn draw(
        &mut self,
        p: &mut Painter<'_>,
        card: Rect,
        pal: &mdshared_ui::theme::Palette,
        tab: Option<Rect>,
    ) -> Option<Rect> {
        use mdshared_ui::menu::{Glass, Item, Look, Menu};
        let glass = crate::feedback::glass();
        if card.h < 1. || card.w < 1. {
            return None;
        }
        // One continuous contrast-fitted surface including the tab. The variable
        // rows and hit regions are drawn separately. Look caps bands at 256 DIP.
        if !self
            .0
            .as_ref()
            .is_some_and(|(r, g, _)| *r == card && *g == glass)
        {
            let bands = (card.h / 256.).ceil() as usize;
            let mut look = Look::ROUNDED;
            look.soft_shadow = true;
            look.glass = glass.then_some(Glass::DEFAULT.with_pointer_hover_fill_only());
            look.pad = 0.;
            look.row = card.h / bands as f32;
            let spans = (0..bands).map(|_| Item::new((), "")).collect();
            let menu = Menu::new(spans, card.x, card.y, false)
                .with_look(look)
                .max_width(card.w)
                .min_width(card.w);
            self.0 = Some((card, glass, menu));
        }
        let (_, _, menu) = self.0.as_mut()?;
        let area = card.inset(-4.);
        menu.place_in(p, area);
        let joined = tab.filter(|&r| menu.draw_join_under(p, pal, r));
        menu.draw_in(p, pal, area);
        joined.filter(|&r| menu.draw_join_over(p, pal, r))
    }
    pub(crate) fn invalidate(&mut self) {
        if let Some((_, _, menu)) = &mut self.0 {
            menu.under_changed();
        }
    }
}

impl Overlay {
    pub(crate) fn invalidate_glass(&mut self) {
        self.glass.invalidate();
    }
    fn is_main_menu(&self) -> bool {
        self.kind == Kind::Menu && !self.queue_menu
    }

    pub fn attach(
        &mut self,
        hits: &[(Rect, String)],
        limit: &str,
        anim: Option<&mut mdshared_ui::anim::Animator>,
    ) {
        self.entrance = anim.map(|a| {
            a.value_from(
                ("dropdown", self.kind as u8),
                0.62_f32,
                1.,
                mdshared_ui::anim::document::MENU_ENTER,
            )
        });
        let key = match self.kind {
            Kind::Menu if self.queue_menu => "queueMenu",
            Kind::Menu => "menu",
            Kind::Limit if self.limit_x.is_some() => "limit",
            _ => {
                self.tab = None;
                return;
            }
        };
        self.tab = hits.iter().rev().find(|(_, k)| k == key).map(|(r, _)| *r);
        if key == "limit" {
            self.limit_title = crate::shell::limit_title(limit);
        }
    }

    fn menu_surface(&mut self, p: &mut Painter<'_>, card: Rect, c: &Colors) {
        let mut pal = if c.dark { DARK } else { LIGHT };
        pal.popup = c.popup;
        pal.popup_line = c.edge;
        if let Some(r) = self.glass.draw(p, card, &pal, self.tab) {
            match self.kind {
                Kind::Menu if self.queue_menu => {
                    p.icon(mdshared_ui::glyph::DOWN, 12., r.cx(), r.cy(), c.text)
                }
                Kind::Menu => p.icon(crate::shell::MENU, 13., r.cx(), r.cy(), c.text),
                _ if r.w <= 40. => p.icon(mdshared_ui::glyph::SLIDERS, 13., r.cx(), r.cy(), c.text),
                _ => {
                    p.text(
                        Ui,
                        12.,
                        r.x + 15.,
                        r.cy(),
                        &self.limit_title,
                        c.text,
                        r.w - 32.,
                    );
                    p.icon(mdshared_ui::glyph::UP, 11., r.right() - 9., r.cy(), c.text);
                }
            }
        }
    }
    pub fn completed_only(&self) -> bool {
        self.kind == Kind::Delete && self.completed_only
    }
    pub fn delete(&mut self, files: bool) {
        self.open("delete");
        self.files = files;
    }
    pub(crate) fn showing_jobs(&self) -> bool {
        self.kind == Kind::Jobs
    }
    pub(crate) fn columns_at(&mut self, x: f32, y: f32) {
        self.open("columns");
        self.column_anchor = Some((x, y));
    }
    pub fn jobs(&mut self, x: f32, y: f32) {
        self.open("jobs");
        self.anchor = (x, y);
    }
    pub(crate) fn limit(
        &mut self,
        x: Option<f32>,
        spec: &'static LimitSpec,
        settings: &Value,
        current: &str,
        edit: bool,
    ) {
        let anchor = x.or(self.limit_x);
        self.close();
        self.limit_x = anchor;
        self.limit_spec = Some(spec);
        let mut add = |id: String, label: String, hint: String| {
            self.rows.push(Row {
                id,
                label,
                hint,
                active: true,
                menu: None,
            });
        };
        if edit {
            self.kind = Kind::LimitEdit;
            self.limit_original = settings[spec.key].as_u64();
            self.editor = FieldInput::new().timer_name("inbound.limit.input");
            self.query.set_text(current);
            self.query.select_all();
            add(
                format!("{}:apply", spec.prefix),
                "Set".into(),
                "Enter".into(),
            );
            add("cancel".into(), "Cancel".into(), "Esc".into());
            return;
        }
        self.kind = Kind::Limit;
        let checked = spec.presets.iter().position(|n| {
            (spec.speed() && *n == 0 && current.is_empty()) || n.to_string() == current
        });
        for &n in spec.presets {
            let label = if n == 0 {
                "Unlimited".into()
            } else if spec.speed() {
                format!("{n} MB/s")
            } else {
                n.to_string()
            };
            add(format!("{}:{n}", spec.prefix), label, String::new());
        }
        add(
            format!("{}:custom", spec.prefix),
            "Custom…".into(),
            if checked.is_none() {
                current.into()
            } else {
                String::new()
            },
        );
        if spec.speed() {
            for other in &LIMITS[1..] {
                let hint = match (
                    settings[other.key].as_u64(),
                    settings["maxConnectionsPerHost"].as_u64(),
                ) {
                    (Some(n), Some(cap)) if other.key == "defaultConnections" && n > cap => {
                        format!("{n} · cap {cap}/server ›")
                    }
                    (Some(n), _) => format!("{n} ›"),
                    _ => "›".into(),
                };
                add(other.prefix.into(), other.title.into(), hint);
            }
        } else {
            add("limit".into(), "‹ All limits".into(), String::new());
        }
        self.checked = checked.or_else(|| (!current.is_empty()).then_some(spec.presets.len()));
        self.focus = self.checked.unwrap_or(0);
        self.reveal = true;
    }
    pub(crate) fn limit_input(&self, spec: &LimitSpec) -> Option<&str> {
        (self.kind == Kind::LimitEdit && self.limit_spec?.prefix == spec.prefix)
            .then(|| self.query.text().trim())
    }
    pub(crate) fn invalid_limit(&mut self) {
        self.query.select_all();
        self.first();
        self.limit_error = true;
    }
    pub(crate) fn limit_changed(&self, settings: &Value) -> bool {
        self.limit_spec
            .is_some_and(|spec| settings[spec.key].as_u64() != self.limit_original)
    }
    pub(crate) fn discard_options(&mut self, action: &str, target: Option<Value>) {
        self.close();
        self.kind = Kind::DiscardOptions;
        self.focus = 2;
        self.options_switch = Some((action.to_owned(), target));
    }
    pub(crate) fn confirming_options(&self) -> bool {
        self.kind == Kind::DiscardOptions
    }
    pub(crate) fn take_options_switch(&mut self) -> Option<(String, Option<Value>)> {
        let pending = self.options_switch.take()?;
        self.close();
        Some(pending)
    }
    pub fn focused(&self) -> &str {
        match self.kind {
            kind if kind.confirmation() => match self.focus {
                0 if self.kind == Kind::Delete => "confirm.toggleFiles",
                1 => self.primary(),
                _ => "cancel",
            },
            Kind::Palette if !self.keyboard => "palette.query",
            _ => self.rows.get(self.focus).map_or("", |r| r.id.as_str()),
        }
    }
    pub(crate) fn palette_query_bounds(&self) -> Option<Rect> {
        self.field_area
            .filter(|_| self.kind == Kind::Palette)
            .map(|area| area.frame())
            .filter(|rect| rect.w > 0. && rect.h > 0.)
    }

    pub(crate) fn edit_palette_query(&mut self, value: Option<&str>) -> bool {
        if self.palette_query_bounds().is_none() {
            return false;
        }
        self.keyboard = false;
        self.editor.cancel();
        if let Some(value) = value {
            self.query.set_text(value);
            self.first();
        }
        true
    }

    pub fn open(&mut self, id: &str) {
        if id == "confirm.toggleFiles" && self.kind == Kind::Delete {
            if self.completed_only {
                return;
            }
            self.files = !self.files;
            self.focus = 0;
            return;
        }
        self.close();
        self.strip_only = id == crate::filters::REMOVE_COMPLETED;
        self.completed_only = self.strip_only || id == "delete-completed";
        self.queue_menu = id == "queueMenu";
        self.kind = match id {
            "menu" | "queueMenu" => Kind::Menu,
            "palette" => Kind::Palette,
            "columns" => Kind::Columns,
            "jobs" => Kind::Jobs,
            "delete" | "delete-completed" | crate::filters::REMOVE_COMPLETED => Kind::Delete,
            "cancel-package" => Kind::CancelPackage,
            "cancel-job" => Kind::CancelJob,
            "cancel-torrent" => Kind::CancelTorrent,
            _ => return,
        };
        if self.kind.confirmation() {
            self.focus = 2; // Optional checkbox, destructive action, safe action.
            return;
        }
        if self.kind == Kind::Columns {
            for col in &COLUMNS {
                self.rows.push(Row {
                    id: format!("column:{}", col.key),
                    label: col.label.into(),
                    hint: String::new(),
                    active: !matches!(col.key, "name" | "icon"),
                    menu: None,
                });
            }
            self.rows.push(Row {
                id: "column:reset".into(),
                label: "Reset columns".into(),
                hint: String::new(),
                active: true,
                menu: None,
            });
        } else if self.is_main_menu() {
            self.rows = menu::rows();
        } else {
            let commands = if self.kind == Kind::Jobs {
                JOBS
            } else if self.kind == Kind::Menu {
                QUEUE_MENU
            } else {
                PALETTE
            };
            self.rows = commands
                .iter()
                .map(|&(id, label, hint)| Row {
                    id: id.into(),
                    label: label.into(),
                    hint: hint.into(),
                    active: false,
                    menu: None,
                })
                .collect();
        }
        self.first();
        if self.kind == Kind::Palette {
            self.editor = FieldInput::new().timer_name("inbound.palette.input");
        }
    }

    pub(crate) fn add_next(&mut self) {
        self.rows.insert(
            1,
            Row {
                id: "downloadNext".into(),
                label: "Download next".into(),
                hint: String::new(),
                active: true,
                menu: None,
            },
        );
        self.first();
    }

    pub(crate) fn add_meeting(&mut self, id: String, active: bool, hint: String) {
        self.rows.push(Row {
            id,
            label: if active {
                "End meeting mode"
            } else {
                "Meeting mode"
            }
            .into(),
            hint,
            active: true,
            menu: None,
        });
    }
    pub fn add_queues(&mut self, settings: &Value, jobs: &[Value]) {
        self.queues = crate::queues::shortcuts(settings, jobs);
        let at = self
            .rows
            .iter()
            .position(|r| self.kind == Kind::Menu && r.id == "queues")
            .map_or(self.rows.len(), |i| i + 1);
        let main_menu = self.is_main_menu();
        self.rows.splice(
            at..at,
            self.queues.iter().enumerate().map(|(i, q)| {
                let label = q.label();
                let icon = if label.starts_with("Start") {
                    mdshared_ui::glyph::PLAY
                } else {
                    menu::STOP
                };
                Row {
                    label,
                    id: format!("quickQueue:{i}"),
                    hint: if main_menu {
                        String::new()
                    } else {
                        "Queues".into()
                    },
                    active: false,
                    menu: main_menu.then_some(menu::Meta {
                        column: menu::Column::Left,
                        section: menu::SECTION_SCHEDULING,
                        icon,
                    }),
                }
            }),
        );
    }
    pub(crate) fn queue_request(
        &self,
        index: &str,
        settings: &Value,
        jobs: &[Value],
    ) -> Option<Value> {
        if !matches!(self.kind, Kind::Menu | Kind::Palette) {
            return None;
        }
        self.queues
            .get(index.parse::<usize>().ok()?)?
            .request(settings, jobs)
    }

    /// Give the query and its context menu first refusal before command navigation.
    pub fn input<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.editor.menu_open() && self.bar_input(event) {
            cx.request_redraw_all();
            return true;
        }
        if matches!(event, Event::PointerLeave) && self.pointer.take().is_some() {
            cx.request_redraw_all();
        }
        let Some(area) = self.field_area else {
            return false;
        };
        let outcome = self.editor.on_event(cx, &mut self.query, area, true, event);
        if outcome == FieldOutcome::Edited {
            self.first();
        }
        outcome.taken()
    }

    fn bar_input(&mut self, event: &Event) -> bool {
        let held = self.bar.captured();
        if self
            .bar
            .event(event, &mut self.scroll, self.bar_max, self.bar_page)
            && (held || self.bar.captured())
        {
            self.pointer = None;
            self.reveal = false;
            return true;
        }
        false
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
        if self.kind != Kind::Palette {
            return None;
        }
        let text = self.query.text().trim();
        let (scheme, _) = text.split_once(':')?;
        ["http", "https", "magnet"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
            .then_some(text)
    }

    fn shown(&self) -> Vec<usize> {
        if self.kind != Kind::Palette {
            return (0..self.rows.len()).collect();
        }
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
        self.limit_error = false;
        let shown = self.shown();
        self.focus = shown
            .iter()
            .copied()
            .find(|&i| self.rows[i].active)
            .or_else(|| shown.first().copied().filter(|_| self.kind.command_list()))
            .unwrap_or(usize::MAX);
        self.pointer = None;
        self.scroll = 0.;
        self.bar.clear();
        self.reveal = true;
    }

    fn capabilities(&mut self, enabled: &dyn Fn(&str) -> bool) {
        if matches!(
            self.kind,
            Kind::Menu | Kind::Palette | Kind::Limit | Kind::LimitEdit | Kind::Jobs
        ) {
            let mut changed = false;
            for row in &mut self.rows {
                let active = row.id == "cancel" || enabled(&row.id);
                changed |= row.active != active;
                row.active = active;
            }
            if changed
                && !(self.keyboard && self.kind.command_list())
                && !self.rows.get(self.focus).is_some_and(|r| r.active)
            {
                self.first();
            }
        }
    }

    fn primary(&self) -> &'static str {
        if self.kind == Kind::DiscardOptions {
            "confirm.discardOptions"
        } else if self.kind == Kind::CancelPackage {
            "confirm.cancelPackage"
        } else if matches!(self.kind, Kind::CancelJob | Kind::CancelTorrent) {
            "confirm.cancelJob"
        } else if self.files {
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
        let editing = palette || self.kind == Kind::LimitEdit;
        let confirmation = self.kind.confirmation();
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
            Event::Text(text) if editing => {
                if self.query.commit_ime(text) {
                    self.first();
                }
                return None;
            }
            Event::Preedit(preedit) if editing => {
                self.query.set_preedit(preedit.clone());
                return None;
            }
            Event::Key(k) => k,
            _ => return None,
        };
        let key = k.name.as_ref()?;
        // A shortcut must not silently arm the destructive button. Only
        // Shift+Tab needs a modifier inside a confirmation.
        if confirmation
            && *key != Escape
            && (k.mods.ctrl || k.mods.control || k.mods.alt || (k.mods.shift && *key != Tab))
        {
            return None;
        }
        match key {
            Escape => return Some("cancel".into()),
            Char('k') if k.mods.ctrl && !confirmation && !k.repeat => {
                return Some(if palette { "cancel" } else { "palette" }.into());
            }
            Enter | Space if *key == Enter || !editing => {
                if k.repeat || k.mods.ctrl || k.mods.alt {
                    return None;
                }
                if confirmation {
                    return match self.focus {
                        0 if self.kind == Kind::Delete => {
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
            Tab if self.is_main_menu() => return Some("cancel".into()),
            Left | Right if self.is_main_menu() => {
                let bounds = self
                    .menu_bounds
                    .unwrap_or_else(|| Rect::new(0., 0., 1280., 800.));
                let layout = menu::Layout::compute(&self.rows, bounds, self.tab);
                let target = if *key == Left {
                    menu::Column::Left
                } else {
                    menu::Column::Right
                };
                if let Some(next) = layout.move_horizontal(self.focus, self.keyboard, target) {
                    self.keyboard = true;
                    self.pointer = None;
                    self.focus = next;
                    self.reveal = true;
                }
                return None;
            }
            Up | Down | Tab => {}
            Left | Right if confirmation => {}
            Home | End if !editing => {}
            _ if editing => {
                if self.query.handle_key(key, k.mods, k.text.as_deref(), true) == Some(true) {
                    self.first();
                }
                return None;
            }
            _ => return None,
        }
        let choices: Vec<_> = match self.kind {
            Kind::Delete if matches!(self.summary, Some((0, _, _))) => vec![2],
            Kind::Delete if self.completed_only => vec![1, 2],
            Kind::Delete => vec![0, 1, 2],
            kind if kind.confirmation() => vec![1, 2],
            kind if kind.command_list() => self.shown(),
            _ => self
                .shown()
                .into_iter()
                .filter(|&i| self.rows[i].active)
                .collect(),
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
            // DialogArrowRules: arrows stop at either end; Tab still cycles.
            Left | Up if confirmation => pos.saturating_sub(1),
            Right | Down if confirmation => (pos + 1).min(n - 1),
            _ if !self.keyboard
                && matches!(
                    self.kind,
                    Kind::Menu | Kind::Columns | Kind::Limit | Kind::Jobs
                ) =>
            {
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
        self.pointer = None;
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
        // The mockup's scrims are children of .workspace, between the shell bars.
        let workspace = Rect::new(bounds.x, bounds.y + 46., bounds.w, (bounds.h - 74.).max(0.));
        let clip = p.clip(if self.kind == Kind::Menu || self.tab.is_some() {
            bounds
        } else {
            workspace
        });
        self.capabilities(enabled);
        if self.kind.confirmation() {
            self.confirm(p, bounds, workspace, jobs, &c, hit);
            p.restore(clip);
            return;
        }
        if self.is_main_menu() {
            self.draw_main_menu(p, bounds, dark, &c, enabled, hit);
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
            let gap = if reset || self.limit_spec.is_some_and(|s| i == s.presets.len() + 1) {
                9.
            } else if self.kind == Kind::Menu
                && !self.queue_menu
                && matches!(self.rows[i].id.as_str(), "scheduler" | "whats-new")
            {
                7.
            } else {
                0.
            };
            let h = if palette {
                PALETTE_ROW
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
            p.fill_a(workspace, [0; 3], 0.35);
            (600_f32.min(bounds.w * 0.92), 1., 46., 98.)
        } else if self.limit_spec.is_some() {
            (
                286.,
                5.,
                if self.kind == Kind::LimitEdit {
                    92.
                } else {
                    30.
                },
                46.,
            )
        } else if columns {
            (236., 6., 26., 76.)
        } else {
            (250., 6., 0., 44.)
        };
        let w = width.min((bounds.w - 20.).max(0.));
        let x = if palette {
            (bounds.w - w) / 2.
        } else if self.limit_spec.is_some() {
            self.limit_x.map_or((bounds.w - w) / 2., |anchor| {
                (anchor - bounds.x).clamp(0., (bounds.w - w).max(0.))
            })
        } else if columns {
            (bounds.w - w - 18.).max(0.)
        } else {
            10.
        };
        let bottom = if self.kind == Kind::Menu {
            bounds.bottom()
        } else {
            workspace.bottom()
        };
        let viewport = if palette {
            height.min(PALETTE_ROWS * PALETTE_ROW)
        } else {
            height
        };
        let top = self.tab.map_or(top, |t| t.bottom() - bounds.y);
        let x = self.tab.map_or(x, |t| {
            let anchor = if columns { t.right() - w } else { t.x };
            (anchor - bounds.x).clamp(0., (bounds.w - w).max(0.))
        });
        let h = (viewport + header + 2. * pad).min((bottom - bounds.y - top - 10.).max(0.));
        let card = if let Some((x, y)) = self.column_anchor {
            Rect::new(
                x.clamp(workspace.x, (workspace.right() - w).max(workspace.x)),
                y.clamp(workspace.y, (workspace.bottom() - h).max(workspace.y)),
                w,
                h,
            )
        } else if self.kind == Kind::Jobs {
            Rect::new(
                self.anchor
                    .0
                    .clamp(workspace.x, (workspace.right() - w).max(workspace.x)),
                self.anchor
                    .1
                    .clamp(workspace.y, (workspace.bottom() - h).max(workspace.y)),
                w,
                h,
            )
        } else {
            Rect::new(bounds.x + x, bounds.y + top, w, h)
        };
        let fade = self.entrance.filter(|&t| t < 1.).map(|t| {
            let h = self.tab.map_or(0., |r| r.h);
            (
                p.snapshot(Rect::new(card.x, card.y - h, card.w, card.h + h).inset(-46.)),
                t,
            )
        });
        if palette || self.kind == Kind::LimitEdit {
            popup(p, bounds, card, self.kind, &c, hit);
        } else {
            outside(bounds, card, hit);
            if columns && card.w > 0. && card.h > 0. {
                hit(card, "noop");
            }
            self.menu_surface(p, card, &c);
        }
        let inside = p.clip(card.inset(1.));
        if let Some(spec) = self.limit_spec {
            p.text(
                Semibold,
                13.,
                card.x + 15.,
                card.y + 18.,
                spec.title,
                c.text,
                w - 30.,
            );
            if self.kind == Kind::LimitEdit {
                let hint = if self.limit_error {
                    format!("Enter {}", spec.range)
                } else {
                    spec.range.into()
                };
                p.text(
                    Ui,
                    12.,
                    card.x + 15.,
                    card.y + 81.,
                    &hint,
                    if self.limit_error { c.hi } else { c.muted },
                    w - 30.,
                );
            }
        }
        if palette || self.kind == Kind::LimitEdit {
            let frame = if palette {
                let inner = card.inset(1.);
                Rect::new(inner.x, inner.y, inner.w, inner.h.min(45.))
            } else {
                let r = Rect::new(card.x + 12., card.y + 33., w - 24., 34.);
                p.frame(r, 5., c.card, c.accent);
                r
            };
            let text = FieldHit {
                area: Rect::new(frame.x + 16., frame.y, (frame.w - 32.).max(0.), frame.h),
                face: Ui,
                size: if palette { 14.5 } else { 14. },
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
                    placeholder: [117; 3],
                    selection: c.accent,
                    caret: c.text,
                },
                if palette {
                    "Type a command, server or remote, or paste a URL…"
                } else {
                    "Enter a value"
                },
                true,
                true,
            ));
            p.fill(Rect::new(card.x + 1., card.y + header, w - 2., 1.), c.line);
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
        self.bar_max = (height - view.h).max(0.);
        self.bar_page = view.h;
        self.scroll = self.scroll.min(self.bar_max);
        let bar = mdshared_ui::scroll::scrollbar(view, height, view.h, self.scroll);
        let mut hint = None;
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
            let target = Rect::new(r.x, start, r.w - bar.map_or(0., |(t, _)| t.w), end - start);
            if row.active {
                hit(target, &row.id);
            }
            let selected =
                self.focus == i && (palette || self.keyboard || self.kind == Kind::LimitEdit);
            let hovered = self.hot(target);
            if (row.active || self.kind.command_list()) && (hovered || selected) {
                if palette && selected {
                    p.frame(r, 6., c.on, c.line);
                } else if palette {
                    p.fill(r, c.on);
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
            let fade = |color| {
                if row.active {
                    color
                } else {
                    mix(c.popup, color, 0.55)
                }
            };
            let margin = if palette && self.focus == i {
                15.
            } else if palette {
                14.
            } else {
                10.
            };
            let mut left = r.x + margin;
            let mut right = r.right() - margin;
            if self.kind == Kind::Limit {
                if self.checked == Some(i) {
                    p.text(Ui, 12.5, left, r.cy(), "✓", fade(c.accent), 18.);
                }
                left += 18.;
            } else if columns && i < COLUMNS.len() {
                if list.visible(COLUMNS[i].key) {
                    p.text(Ui, 12.5, left, r.cy(), "✓", fade(c.accent), 18.);
                }
                left += 18.;
            }
            // Chromium rounds the badge and label baselines in opposite
            // directions at half-pixel scale factors.
            let baseline = if palette {
                (p.scale.fract() * 2.).min(1.) / p.scale
            } else {
                0.
            };
            if !row.hint.is_empty() {
                let kw = p.measure(Ui, 10.5, &row.hint) + 14.;
                let key = Rect::new(right - kw, r.cy() - 9., kw, 18.);
                p.frame(key, 4., fade(c.card), fade(c.line));
                p.text_center(
                    Ui,
                    10.5,
                    Rect::new(key.x, key.y - baseline, key.w, key.h),
                    &row.hint,
                    fade(c.muted),
                );
                right -= kw + 4.;
            }
            // Native 12.5 px glyphs have less edge coverage than the browser's.
            // Compensate for both active and locked labels without changing metrics.
            let label_ink = match (columns && dark, row.active) {
                (true, true) => [239; 3],
                (true, false) => [155; 3],
                _ => fade(c.text),
            };
            p.text(
                Ui,
                if palette { 13. } else { 12.5 },
                left,
                r.cy() + baseline,
                &row.label,
                label_ink,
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
            let x = target.x.min(bounds.right() - width);
            let y = if target.bottom() + 32. <= bottom {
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
        p.restore(clip);
        if palette || self.kind == Kind::LimitEdit {
            let theme = if dark { DARK } else { LIGHT };
            self.editor.draw_menu(p, &theme, bounds);
        }
    }

    fn confirm(
        &mut self,
        p: &mut Painter<'_>,
        b: Rect,
        workspace: Rect,
        jobs: &[Value],
        c: &Colors,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        let package = self.kind != Kind::Delete;
        let single = matches!(self.kind, Kind::CancelJob | Kind::CancelTorrent);
        let max_width: f32 = if package { 520. } else { 500. };
        let w = max_width.min((workspace.w - 36.).max(0.) * 0.94);
        let mut lines = Vec::new();
        if package {
            // Preserve the reference break across font backends; wrap further on narrow windows.
            for mut remaining in match self.kind {
                Kind::DiscardOptions => ["You’ll lose your unsaved changes in Options.", ""],
                Kind::CancelJob => ["Cancel this transfer and delete its partial file?", ""],
                Kind::CancelTorrent => ["Cancel this torrent and delete its partial files?", ""],
                _ => [
                    "Cancel the unfinished files in this package? Completed files and partial data are",
                    "kept. Resume can undo this only if the cancel stopped every file in the package.",
                ],
            } {
                while !remaining.is_empty() {
                    let mut end = remaining.len();
                    while p.measure(Ui, 13., &remaining[..end]) > w - 38. {
                        let Some(space) = remaining[..end].rfind(' ') else {
                            break;
                        };
                        end = space;
                    }
                    lines.push(&remaining[..end]);
                    remaining = remaining[end..].trim_start();
                }
            }
        }
        let h = if package {
            144. + 17. * lines.len() as f32
        } else {
            192.
        };
        let r = Rect::new(
            workspace.x + (workspace.w - w) / 2.,
            workspace.cy() - h / 2.,
            w,
            h,
        );
        p.fill_a(workspace, [0; 3], if c.dark { 0.54 } else { 0.28 });
        popup(p, b, r, self.kind, c, hit);
        let left = r.x + 19.;
        let right = r.right() - 19.;
        let title = if self.kind == Kind::DiscardOptions {
            "Discard changes?"
        } else if single {
            "Cancel download?"
        } else if package {
            "Cancel package?"
        } else if self.completed_only {
            "Remove completed downloads from the list?"
        } else if self.summary.as_ref().map_or(jobs.len(), |s| s.0) == 1 {
            "Delete selected download?"
        } else {
            "Delete selected downloads?"
        };
        let title_y = confirmation_line(r.y + 28., p.scale);
        p.text(Semibold, 16., left, title_y, title, c.text, w - 74.);
        let close = Rect::new(right - 30., r.y + 15., 30., 26.);
        hit(close, "cancel");
        if self.hot(close) {
            p.rbox(close, 6., c.hover);
        }
        p.text_center(Ui, 12., close, "✕", c.text);
        p.fill(Rect::new(r.x + 1., r.y + 55., w - 2., 1.), c.line);
        if package {
            for (i, line) in lines.iter().enumerate() {
                p.text(
                    Ui,
                    13.,
                    left,
                    confirmation_line(r.y + 80.5 + i as f32 * 17., p.scale),
                    line,
                    c.text,
                    w - 38.,
                );
            }
        } else {
            self.delete_body(p, r, jobs, c, hit);
        }

        let footer = Rect::new(r.x + 1., r.bottom() - 56., w - 2., 55.);
        p.rbox(footer, 9., c.bar);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 12.), c.bar);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 1.), c.line);
        // Reference button widths include Arial metrics, padding and both borders.
        let (action, safe, dw, cw) = if self.kind == Kind::DiscardOptions {
            ("Discard", "Keep", 84., 68.)
        } else if single {
            ("Cancel download", "Keep it", 136., 77.)
        } else if package {
            ("Cancel package", "Keep downloading", 120.5, 128.875)
        } else if self.completed_only {
            ("Remove", "Cancel", 78., 64.921875)
        } else {
            ("Delete", "Cancel", 63.53125, 64.921875)
        };
        let primary = Rect::new(right - cw - 8. - dw, footer.y + 13., dw, 30.);
        let cancel = Rect::new(right - cw, primary.y, cw, 30.);
        if self.focus == 1 {
            focus(p, primary, 6., c.bar, c.hi);
        }
        if self.focus == 2 {
            focus(p, cancel, 6., c.bar, c.hi);
        }
        p.rbox(primary, 6., [196, 43, 28]);
        // The HTML buttons use Arial, whose ink sits higher than the UI face.
        let label_rect = |r: Rect| Rect::new(r.x, r.y - 1., r.w, r.h);
        p.text_center(Semibold, 12.5, label_rect(primary), action, [255; 3]);
        p.frame(
            cancel,
            6.,
            if self.hot(cancel) { c.hover } else { c.card },
            c.line,
        );
        p.text_center(Ui, 12.5, label_rect(cancel), safe, c.text);
        if !matches!(self.summary, Some((0, _, _))) {
            hit(primary, self.primary());
        }
        hit(cancel, "cancel");
    }

    fn delete_body(
        &mut self,
        p: &mut Painter<'_>,
        r: Rect,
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
        if *count == 0 {
            self.focus = 2;
        }
        let w = r.w;
        let left = r.x + 19.;
        let cy = confirmation_line(r.y + 80.5, p.scale);
        let prefix = p.text(Ui, 13., left, cy, "Remove ", c.text, w - 38.);
        let suffix = p.measure(Ui, 13., " from the list?");
        // Match the wider <strong> run with the toolkit's heaviest face.
        // Use its actual elided advance to keep the question on the same line.
        let used = p.text(
            Semibold,
            13.45,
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
        let check = Rect::new(left, r.y + 101., w - 38., 19.);
        if self.completed_only {
            p.text(
                Ui,
                13.,
                left,
                check.cy(),
                "Files stay on disk. Seeding stops for removed torrents.",
                c.text,
                w - 38.,
            );
            return;
        }
        if *count != 0 {
            hit(check, "confirm.toggleFiles");
        }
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
                [255; 3],
                if self.hot(check) { c.accent } else { [118; 3] },
            );
        }
        let label_y = confirmation_line(check.cy(), p.scale);
        p.text(Ui, 12.5, left + 27., label_y, label, c.text, w - 65.);
    }
}

// At fractional DPI the browser rounds the line baseline up where the
// toolkit rounds the centered layout down. Keep hit rectangles in DIPs.
fn confirmation_line(cy: f32, scale: f32) -> f32 {
    if (cy * scale).fract() < 0.5 {
        cy + (scale.fract() * 2.).min(1.) / scale
    } else {
        cy
    }
}

fn focus(p: &mut Painter<'_>, r: Rect, radius: f32, bg: Rgb, ink: Rgb) {
    if !crate::feedback::keyboard() {
        return;
    }
    p.rbox(r.inset(-4.), radius + 4., ink);
    p.rbox(r.inset(-2.), radius + 2., bg);
}

fn popup(
    p: &mut Painter<'_>,
    b: Rect,
    r: Rect,
    kind: Kind,
    c: &Colors,
    hit: &mut dyn FnMut(Rect, &str),
) {
    outside(b, r, hit);
    let (radius, shade) = match kind {
        Kind::Palette => (10., Shade::new(0., 18., 48., 0.6)),
        kind if kind.confirmation() => (10., Shade::new(0., 20., 54., 0.6)),
        _ => (8., Shade::new(0., 12., 32., 0.5)),
    };
    p.soft_shadow(r, radius, &[shade], 1.);
    p.frame(r, radius, c.popup, c.edge);
}

fn outside(b: Rect, r: Rect, hit: &mut dyn FnMut(Rect, &str)) {
    for area in [
        Rect::new(b.x, b.y, b.w, r.y - b.y),
        Rect::new(b.x, r.bottom(), b.w, b.bottom() - r.bottom()),
        Rect::new(b.x, r.y, r.x - b.x, r.h),
        Rect::new(r.right(), r.y, b.right() - r.right(), r.h),
    ] {
        if area.w > 0. && area.h > 0. {
            hit(area, "overlay:backdrop");
        }
    }
}

pub(crate) fn modal_shadow(p: &mut Painter<'_>, panel: Rect, dark: bool) {
    if dark {
        p.soft_shadow(panel, 10., &[Shade::new(0., 20., 54., 0.6)], 1.);
    } else {
        p.shadow(panel, 10., false);
    }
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
    fn options_discard_defaults_to_keep_and_closing_retires_the_target() {
        let mut o = Overlay::default();
        o.discard_options("local", None);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("cancel"));
        key(&mut o, Left);
        assert_eq!(
            key(&mut o, Space).as_deref(),
            Some("confirm.discardOptions")
        );
        assert_eq!(key(&mut o, Escape).as_deref(), Some("cancel"));
        o.close();
        assert!(o.take_options_switch().is_none());
    }
    #[test]
    fn package_cancel_only_accepts_the_explicit_primary_action() {
        let mut o = Overlay::default();
        o.open("delete");
        o.open("confirm.toggleFiles");
        o.open("cancel-package");
        assert_eq!(o.focused(), "cancel");
        assert_eq!(key(&mut o, Enter).as_deref(), Some("cancel"));
        key(&mut o, Left);
        assert_eq!(o.focused(), "confirm.cancelPackage");
        assert_eq!(key(&mut o, Escape).as_deref(), Some("cancel"));
        assert_eq!(key(&mut o, Enter).as_deref(), Some("confirm.cancelPackage"));
        key(&mut o, Tab);
        assert_eq!(key(&mut o, Space).as_deref(), Some("cancel"));
        key(&mut o, Tab);
        assert_eq!(key(&mut o, Space).as_deref(), Some("confirm.cancelPackage"));
        o.open("cancel-package");
        assert_eq!(o.focused(), "cancel");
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
    fn connected_glass_reuses_the_backdrop_until_contents_change() {
        let mut surface = MenuSurface::default();
        let mut image = mdshared_text::Bitmap::new(900, 1200);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut p = Painter::new(&mut image, &mut gfx, 1.5);
        let tab = Rect::new(10., 39.5, 30.78125, 26.);
        let card = Rect::new(10., tab.bottom(), 578., 680.);
        let _glass = crate::feedback::Materials::enter(true);
        for frame in 0..3 {
            p.fill(card, [32; 3]);
            if frame == 2 {
                p.fill(Rect::new(36., 132., 100., 70.), [31, 88, 162]);
                surface.invalidate();
            }
            assert_eq!(surface.draw(&mut p, card, &DARK, Some(tab)), Some(tab));
            let menu = &surface.0.as_ref().unwrap().2;
            assert_eq!(menu.glass_taken(), if frame == 2 { 2 } else { 1 });
            assert!(menu.glass_tint().is_some());
            assert!((menu.rect().right() - card.right()).abs() <= 0.5);
            assert!((menu.rect().bottom() - card.bottom()).abs() <= 0.5);
        }
        let _opaque = crate::feedback::Materials::enter(false);
        assert_eq!(surface.draw(&mut p, card, &LIGHT, Some(tab)), Some(tab));
        assert_eq!(surface.0.as_ref().unwrap().2.glass_taken(), 0);
    }

    #[test]
    fn menu_and_palette_exclude_ambiguous_queue_ids() {
        let settings = serde_json::json!({"queues":[
            {"id":7,"name":"Night","generation":"01010101-0000-4000-8000-000000000001","isRunning":false},
            {"id":7,"name":"Old"},
            {"id":9,"name":"Day","generation":"02020202-0000-4000-8000-000000000002","isRunning":true}]});
        for kind in ["menu", "palette", "queueMenu"] {
            let mut o = Overlay::default();
            o.open(kind);
            o.add_queues(&settings, &[]);
            assert_eq!(o.queues.len(), 1);
            assert_eq!(o.queue_request("0", &settings, &[]).unwrap()["queueId"], 9);
            assert!(
                o.rows
                    .iter()
                    .any(|r| r.id == "quickQueue:0" && r.label.contains("Day"))
            );
            if kind == "menu" {
                assert_eq!(o.rows.last().unwrap().id, "exit");
            } else if kind == "queueMenu" {
                assert_eq!(
                    o.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
                    ["scheduler", "queues", "quickQueue:0"]
                );
            }
        }
    }
    #[test]
    fn named_queues_follow_identity_not_index_and_reject_stale_actions() {
        use serde_json::json;
        let mut o = Overlay::default();
        let a = "01010101-0000-4000-8000-000000000001";
        let b = "02020202-0000-4000-8000-000000000002";
        let mut settings = json!({"queues":[
            {"id":7,"name":"Night","generation":a,"isRunning":false},
            {"id":9,"name":"Night","generation":b,"isRunning":true}]});
        o.open("palette");
        o.add_queues(&settings, &[]);
        o.capabilities(&|_| true);
        o.event(&Event::Text("Night".into()));
        assert_eq!(o.shown().len(), 2);
        let choose = |o: &mut Overlay| {
            key(o, Enter)
                .unwrap()
                .strip_prefix("quickQueue:")
                .unwrap()
                .to_owned()
        };
        let start = choose(&mut o);
        key(&mut o, Down);
        let stop = choose(&mut o);
        settings["queues"].as_array_mut().unwrap().reverse();
        assert_eq!(
            o.queue_request(&start, &settings, &[]),
            Some(json!({"action":"start","queueId":7,"expectedQueueGeneration":a}))
        );
        assert_eq!(
            o.queue_request(&stop, &settings, &[]),
            Some(json!({"action":"stop","queueId":9,"expectedQueueGeneration":b}))
        );
        for (field, value) in [
            ("generation", json!(b)),
            ("isRunning", json!(true)),
            ("name", json!("Day")),
        ] {
            let mut changed = settings.clone();
            changed["queues"][1][field] = value;
            assert!(o.queue_request(&start, &changed, &[]).is_none());
        }
        o.close();
        assert!(o.queue_request(&start, &settings, &[]).is_none());
    }
    #[test]
    fn compact_palette_offers_limits_only_when_writable() {
        let mut o = Overlay::default();
        o.open("palette");
        o.capabilities(&|id| id == "add");
        o.event(&Event::Text("download limits".into()));
        assert_eq!(key(&mut o, Enter), None);
        o.capabilities(&|id| id == "limit");
        assert_eq!(key(&mut o, Enter).as_deref(), Some("limit"));
    }

    #[test]
    fn download_hint_shows_only_a_binding_server_cap() {
        let mut o = Overlay::default();
        for (cap, expected) in [(8, "16 · cap 8/server ›"), (16, "16 ›"), (32, "16 ›")] {
            let settings = serde_json::json!({"defaultConnections":16,"maxConnectionsPerHost":cap});
            o.limit(None, &LIMITS[0], &settings, "", false);
            let row = o.rows.iter().find(|r| r.id == "limit:download").unwrap();
            assert_eq!(row.hint, expected);
        }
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
    fn clipped_palette_reserves_the_track_and_releases_over_a_command() {
        use mdshared_ui::gfx::Gfx;
        use mdshared_ui::host::Button;
        let mut o = Overlay::default();
        o.open("palette");
        let mut image = mdshared_text::Bitmap::new(800, 400);
        let mut gfx = Gfx::new();
        let mut rows = Vec::new();
        o.draw(
            &mut Painter::new(&mut image, &mut gfx, 1.),
            Rect::new(0., 0., 800., 400.),
            &List::default(),
            &[],
            true,
            &|_| true,
            &mut |r, id| rows.push((r, id.to_owned())),
        );
        let x = 694.;
        assert!(rows.iter().any(|(r, id)| id == "add" && r.right() < x));
        assert!(o.bar_input(&Event::Press {
            x,
            y: 152.,
            button: Button::Left,
            clicks: 1
        }));
        assert!(o.bar_input(&Event::PointerMove { x: 400., y: 340. }));
        assert!(o.bar_input(&Event::Release {
            x: 400.,
            y: 340.,
            button: Button::Left
        }));
        assert!(o.scroll > 0. && o.scroll == o.bar_max && o.visible());
        assert!(!o.bar_input(&Event::PointerMove { x: 400., y: 160. }));
        assert_eq!(o.scroll, o.bar_max);
    }

    #[test]
    fn palette_wraps_to_extra_commands_and_preserves_disabled_focus_on_redraw() {
        let mut o = Overlay::default();
        o.open("palette");
        o.capabilities(&|id| id == "add");
        key(&mut o, Up);
        assert_eq!(o.focused(), PALETTE.last().unwrap().0);
        o.capabilities(&|id| id == "add");
        assert_eq!(key(&mut o, Enter), None);
        key(&mut o, Down);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("add"));
    }
    #[test]
    fn arrows_skip_locked_columns_but_allow_inspecting_disabled_commands() {
        let mut o = Overlay::default();
        o.open("columns");
        key(&mut o, Down);
        assert_eq!(key(&mut o, Space).as_deref(), Some("column:size"));
        key(&mut o, Up);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("column:reset"));
        o.open("menu");
        o.capabilities(&|id| matches!(id, "add" | "palette"));
        key(&mut o, Down);
        key(&mut o, Down);
        o.capabilities(&|id| matches!(id, "add" | "palette"));
        assert_eq!(o.focused(), "container-import");
        assert_eq!(key(&mut o, Enter), None);
        key(&mut o, Down);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("palette"));
        o.close();
        assert_eq!(key(&mut o, Enter), None);
    }
}
