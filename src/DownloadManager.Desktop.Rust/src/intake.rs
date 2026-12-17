//! Smart Add for local files and magnets. The shell correlates replies by request id.
//! Dispatch `action("intake.next")` once after a reply for multi-line batches.
use crate::field_input::FieldInput;
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect},
    host::{Cx, Event},
    keys::KeyName,
    textarea::{Area, AreaColors, Outcome, TabKey, TextArea},
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet, VecDeque};
use uuid::Uuid;

#[cfg(test)]
mod tests;
mod view;

type Request = (String, Value);
const INSPECT: &str = "torrent.inspect";
const ADD: &str = "torrent.add";
const PREVIEW: &str = "remote.container.preview";
const IMPORT: &str = "remote.container.add";
const SEND: &str = "remote.container.sendToJd";
const CLASSIFY: &str = "remote.classify";
const PROVIDER: &str = "remote.add";
const FOLDER: &str = "host.pickFolder";
const SPACE: &str = "folders.space";
const SETTINGS_GET: &str = "settings.get";
const SETTINGS_UPDATE: &str = "settings.update";
const JOB_FILE: &str = "[Completed torrent download]";
const PRIORITIES: [&str; 4] = ["Skip", "Normal", "High", "Low"];
const MODES: [(&str, &str); 3] = [
    ("startNow", "Start now"),
    ("later", "Download later"),
    ("queue", "Queue"),
];

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("").trim()
}
fn label(v: &Value, fallback: &str) -> String {
    let s = text(v);
    if s.is_empty() || s.contains("://") || s.to_ascii_lowercase().contains("magnet:") {
        return fallback.into();
    }
    s.chars().filter(|c| !c.is_control()).take(300).collect()
}
fn magnet(s: &str) -> bool {
    s.get(..8)
        .is_some_and(|v| v.eq_ignore_ascii_case("magnet:?"))
}
fn job_id(value: &Value) -> Option<Uuid> {
    Uuid::parse_str(value.as_str()?)
        .ok()
        .filter(|id| !id.is_nil())
}

/// Only an explicit selection of a Host-confirmed completed download confers
/// this provenance. Never infer it from an extension or an edited path.
pub fn opens_as_torrent(job: &Value) -> bool {
    let path = text(&job["finalFilePath"]);
    job_id(&job["id"]).is_some()
        && job["state"] == "completed"
        && job["torrentFileReady"] == true
        && job["torrent"].is_null()
        && job["fileRemovedAfterExtraction"] != true
        && job["isRemote"] != true
        && (path.starts_with('/')
            || path.starts_with(r"\\")
            || (path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && path.as_bytes().get(1) == Some(&b':')
                && matches!(path.as_bytes().get(2), Some(b'/' | b'\\'))))
        && !path.chars().any(char::is_control)
}
// Keep ordinary public magnets editable. Never copy tracker URLs, web seeds,
// passkeys or arbitrary query parameters into the reviewed editor or its undo stack.
fn public_magnet(s: &str) -> bool {
    let Some(query) = s.get(8..) else {
        return false;
    };
    let mut parts = query.split('&');
    let Some(hash) = parts.next().and_then(|xt| xt.strip_prefix("xt=urn:btih:")) else {
        return false;
    };
    hash.len() == 40
        && hash.bytes().all(|c| c.is_ascii_hexdigit())
        && parts.next().is_none_or(|part| {
            part.strip_prefix("dn=").is_some_and(|name| {
                name.chars()
                    .all(|c| c.is_alphanumeric() || " ._-()".contains(c))
            })
        })
        && parts.next().is_none()
}
/// Classify a whole paste/drop. Never consume the torrent-looking suffix of
/// an HTTP URL or quietly discard other lines from a mixed drop.
pub fn route(input: &str) -> Option<&'static str> {
    let mut lines = input
        .lines()
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| !s.is_empty());
    let first = lines.next()?;
    if file(first, true) && lines.clone().next().is_none() {
        return Some("container-import");
    }
    std::iter::once(first)
        .chain(lines)
        .all(|s| magnet(s) || file(s, false))
        .then_some("torrent-add")
}

// Host DateTimeOffset uses ISO 8601 with Z or ±HH:MM. The Host enforces
// expiry too; locally, block a stale submission before consuming the preview.
fn expiry(s: &str) -> Option<i64> {
    let number = |a, b| s.get(a..b)?.parse::<i64>().ok();
    let year = number(0, 4)?;
    let month = number(5, 7)?;
    let days_before = |y: i64| {
        let n = y - 1;
        n * 365 + n / 4 - n / 100 + n / 400
    };
    let months = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let mut days = days_before(year) - days_before(1970)
        + months.get(usize::try_from(month - 1).ok()?)?
        + number(8, 10)?
        - 1;
    if month > 2 && days_before(year + 1) - days_before(year) == 366 {
        days += 1
    }
    let offset = if s.ends_with('Z') {
        0
    } else {
        let n = s.len().checked_sub(6)?;
        let sign = match s.as_bytes()[n] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        sign * (60 * number(n + 1, n + 3)? + number(n + 4, n + 6)?)
    };
    Some(((days * 24 + number(11, 13)?) * 60 + number(14, 16)? - offset) * 60 + number(17, 19)?)
}
fn file(s: &str, container: bool) -> bool {
    let b = s.as_bytes();
    let rest = if let Some(unix) = s.strip_prefix('/') {
        if !cfg!(unix)
            || s.starts_with("/dev/")
            || s.starts_with("/proc/")
            || s.starts_with("/sys/")
            || s.contains('\\')
        {
            return false;
        }
        unix
    } else if b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'\\' | b'/')
    {
        &s[3..]
    } else {
        return false;
    };
    s.len() <= 32767
        && !rest.contains([':', '?', '*', '"', '<', '>', '|'])
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && !rest
            .split(['\\', '/'])
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
        && s.rsplit_once('.')
            .is_some_and(|(_, ext)| match ext.to_ascii_lowercase().as_str() {
                "torrent" => !container,
                "dlc" | "ccf" | "rsdf" => container,
                _ => false,
            })
}
// Direct local commands give the Host a path. Managed commands instead use
// the bridge's inspected reference, even if the original no longer exists.
#[cfg(unix)]
fn local_source(path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let path = std::path::Path::new(path);
    let Some(parent) = path.parent().filter(|p| p.is_absolute()) else {
        return false;
    };
    let mut directory = std::path::PathBuf::new();
    for part in parent {
        directory.push(part);
        if !directory.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    let Ok(before) = path.symlink_metadata() else {
        return false;
    };
    if !before.is_file() || before.nlink() != 1 || !(1..=16 * 1024 * 1024).contains(&before.len()) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: name is NUL terminated and statfs initializes info on success.
        unsafe {
            libc::statfs(name.as_ptr(), info.as_mut_ptr()) == 0
                && matches!(
                    info.assume_init().f_type as u32,
                    // ext, XFS, Btrfs, tmpfs, overlay, F2FS, ZFS, FAT, exFAT, NTFS
                    0xef53
                        | 0x58465342
                        | 0x9123683e
                        | 0x01021994
                        | 0x794c7630
                        | 0xf2f52010
                        | 0x2fc12fc1
                        | 0x4d44
                        | 0x2011bab0
                        | 0x5346544e
                )
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
        let Ok(file) = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
        else {
            return false;
        };
        if !file.metadata().is_ok_and(|after| {
            after.is_file()
                && after.nlink() == 1
                && before.dev() == after.dev()
                && before.ino() == after.ino()
        }) {
            return false;
        }
        let mut mount = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: file pins this descriptor; fstatfs initializes mount on success.
        unsafe {
            libc::fstatfs(file.as_raw_fd(), mount.as_mut_ptr()) == 0
                && mount.assume_init().f_flags & libc::MNT_LOCAL as u32 != 0
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    false
}
#[cfg(not(test))]
fn pick(container: bool) -> String {
    let paths = if container {
        mdshared_ui::platform::pick_files(None, "Link container", &["dlc", "ccf", "rsdf"])
    } else {
        mdshared_ui::platform::pick_files(None, "Torrents", &["torrent"])
    };
    paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}
#[cfg(test)]
fn pick(_: bool) -> String {
    String::new()
}

#[derive(Default)]
struct Row {
    id: i32,
    remote_id: String,
    path: String,
    name: String,
    detail: String,
    container_note: String,
    size: Option<u64>,
    enabled: bool,
    selected: bool,
    priority: usize,
}
impl Row {
    fn selected(&self) -> bool {
        self.enabled && self.selected
    }
    fn select(&mut self, on: bool) {
        if self.enabled {
            self.selected = on;
        }
    }
    fn effective_priority(&self) -> usize {
        if self.selected() { self.priority } else { 0 }
    }
    fn cycle_priority(&mut self) {
        let next = (self.effective_priority() + 1) % PRIORITIES.len();
        self.select(next != 0);
        if next != 0 {
            self.priority = next;
        }
    }
}
// Only torrent.inspect can authorize a local fromJobId write. A provider
// classification has a different proof, even though both use sourceToken on IPC.
struct LocalSourceProof {
    hash: String,
    token: String,
}
impl LocalSourceProof {
    fn from_inspection(body: &Value) -> Option<Self> {
        let hash = body["infoHash"].as_str()?;
        if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self {
            hash: hash.into(),
            token: source_token(body)?,
        })
    }
}
fn source_token(body: &Value) -> Option<String> {
    body["sourceToken"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned)
}

#[derive(Default)]
struct Group {
    // Bound to this classification; re-reading or changing route replaces the group.
    provider_token: Option<String>,
    local_proof: Option<LocalSourceProof>,
    listed: Option<Uuid>,
    input: String,
    name: String,
    rows: Vec<Row>,
    open: bool,
    enabled: bool,
    selected: bool,
    provider: bool,
    ask: bool,
    status: String,
    category: String,
    free: Option<u64>,
    inside_container: bool,
    cache: String,
    first_file: usize,
}
impl Group {
    fn chosen(&self) -> bool {
        self.enabled
            && if self.rows.is_empty() {
                self.selected
            } else {
                self.rows.iter().any(Row::selected)
            }
    }
    fn all(&self) -> bool {
        self.chosen() && self.rows.iter().filter(|r| r.enabled).all(Row::selected)
    }
    fn select(&mut self, on: bool) {
        if self.enabled {
            self.selected = on;
            for r in &mut self.rows {
                r.select(on)
            }
        }
    }
    fn bytes(&self) -> u64 {
        self.rows
            .iter()
            .filter(|r| r.selected())
            .filter_map(|r| r.size)
            .fold(0, u64::saturating_add)
    }
    fn inspect(&mut self, b: &Value) {
        self.name = label(
            &b["name"],
            if magnet(&self.input) {
                "Magnet"
            } else {
                "Torrent file"
            },
        );
        if b["ok"] != true
            || !matches!(text(&b["kind"]), "magnet" | "torrentFile")
            || (self.input == JOB_FILE && b["kind"] != "torrentFile")
        {
            self.status = "Could not inspect this torrent".into();
            return;
        }
        if !b["existingJobId"].is_null() {
            self.listed = job_id(&b["existingJobId"]);
            self.status = "Already in the download list".into();
            return;
        }
        self.category = text(&b["destination"]).into();
        self.free = b["freeBytes"].as_u64();
        let mut seen = HashSet::new();
        for f in items(&b["files"]) {
            let Some(id) = index(&f["index"]).filter(|i| seen.insert(*i)) else {
                self.status = "Invalid file list".into();
                return;
            };
            self.rows.push(Row {
                id,
                name: label(&f["path"], "File"),
                size: f["size"].as_u64(),
                enabled: true,
                selected: true,
                priority: 1,
                ..Default::default()
            });
        }
        if b["kind"] == "torrentFile" && self.rows.is_empty() {
            self.status = "No files found".into();
            return;
        }
        self.enabled = true;
        self.selected = true;
        self.open = true;
        self.status.clear();
    }
    fn add(&self, mut body: Value) -> Request {
        body["input"] = json!(self.input);
        let files: Vec<_> = self.rows.iter().filter(|r| r.selected()).collect();
        if self.provider {
            if body["destination"].is_null() && !self.category.is_empty() {
                body["destination"] = json!(self.category)
            }
            body["approveUncached"] = json!(true);
            if !files.is_empty() {
                body["selection"] = json!("chosen");
                if magnet(&self.input) {
                    body["fileIds"] = json!(files.iter().map(|r| &r.remote_id).collect::<Vec<_>>());
                } else {
                    body["filePaths"] = Value::Array(
                        files
                            .iter()
                            .map(|r| json!({"path":r.path,"size":r.size}))
                            .collect(),
                    );
                }
            } else if files.is_empty() && self.ask {
                body["selection"] = json!("ask")
            } else {
                body["selection"] = json!("all")
            }
            return (PROVIDER.into(), body);
        }
        body["files"] = json!(if files.is_empty() && self.ask {
            "askWhenReady"
        } else if files.len() != self.rows.len() {
            "chosen"
        } else {
            "all"
        });
        if body["files"] == "chosen" {
            body["fileIndexes"] = json!(files.iter().map(|r| r.id).collect::<Vec<_>>())
        }
        if files.iter().any(|r| r.priority > 1) {
            body["priorities"]=Value::Array(files.iter().filter(|r|r.priority>1).map(|r|json!({"index":r.id,"priority":PRIORITIES[r.priority].to_ascii_lowercase()})).collect());
        }
        (ADD.into(), body)
    }
    fn classify(&mut self, b: &Value) {
        if b["ok"] != true || !matches!(text(&b["kind"]), "magnet" | "torrentFile") {
            self.status = "Provider could not inspect this torrent".into();
            return;
        }
        self.name = label(&b["name"], &self.name);
        self.cache = match b["cached"].as_bool() {
            Some(true) => "Cached on TorBox",
            Some(false) => "Not cached on TorBox",
            None => "Cache unknown",
        }
        .into();
        for f in items(&b["files"]) {
            let path = f["relativePath"].as_str().unwrap_or_default();
            let id = text(&f["fileId"]);
            let enabled = f["selectable"] == true
                && f["infected"] != true
                && !path.is_empty()
                && f["size"].is_u64()
                && (!magnet(&self.input) || !id.is_empty());
            self.rows.push(Row {
                name: label(&f["relativePath"], "Unavailable file"),
                path: path.into(),
                remote_id: id.into(),
                enabled,
                selected: enabled,
                size: f["size"].as_u64(),
                ..Default::default()
            });
        }
        self.enabled = true;
        self.selected = true;
        self.open = true;
        self.status.clear();
    }
}
fn index(v: &Value) -> Option<i32> {
    i32::try_from(v.as_u64()?).ok()
}

struct Editors {
    source: TextArea,
    source_menu_bar: crate::menu_bar::MenuBar,
    reviewed: String,
    area: Area,
    dest: FramedField,
    input: FieldInput,
    bounds: Rect,
    focus_source: bool,
    caret: Option<Rect>,
}
impl Default for Editors {
    fn default() -> Self {
        let mut dest = FramedField::new().with_undo();
        dest.set_escape_clears(false);
        Self {
            source_menu_bar: Default::default(),
            source: TextArea::new()
                .tab_key(TabKey::MoveFocus)
                .placeholder("Magnet links or .torrent file paths, one per line"),
            reviewed: String::new(),
            area: Area::new(Rect::default(), Face::Mono, 12., 1.),
            dest,
            input: FieldInput::new(),
            bounds: Rect::default(),
            focus_source: true,
            caret: None,
        }
    }
}
/// A review owns the entire current input, not just the next command. Nothing
/// enters the automatic read queue until the user releases that review.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Review {
    Cleanup,
    ProviderRemoval,
    Inspect,
    Preview,
    Route(usize),
    Send,
}

#[derive(Clone, Copy, Default)]
enum FolderStyle {
    LocalWindows,
    Windows,
    Unix,
    #[default]
    Either,
}
impl FolderStyle {
    fn for_host(hello: &Value, default_folder: &str) -> Self {
        let managed = hello["managed"] == true;
        let kind = text(&hello["hostKind"]);
        if !managed && kind == "windows" {
            return Self::LocalWindows;
        }
        if managed && Self::Unix.accepts(default_folder) {
            return Self::Unix;
        }
        if managed && Self::Windows.accepts(default_folder) {
            return Self::Windows;
        }
        match kind {
            "windows" => Self::Windows,
            "linux" | "macos" | "server" => Self::Unix,
            _ => Self::Either,
        }
    }

    fn accepts(self, path: &str) -> bool {
        if path.chars().any(char::is_control) {
            return false;
        }
        let unix = path.starts_with('/') && !path.starts_with("//");
        let windows = matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
        match self {
            Self::Unix => unix,
            Self::Windows => windows,
            Self::Either => unix || windows,
            Self::LocalWindows => {
                windows
                    || path.strip_prefix(r"\\").is_some_and(|tail| {
                        let mut parts = tail.split(['\\', '/']);
                        parts.next().is_some_and(|server| !server.is_empty())
                            && parts.next().is_some_and(|share| !share.is_empty())
                    })
            }
        }
    }

    fn example(self) -> &'static str {
        match self {
            Self::Unix => "/downloads",
            Self::Windows | Self::LocalWindows => r"D:\Downloads",
            Self::Either => r"/downloads or D:\Downloads",
        }
    }
}

enum FolderMemory {
    Read,
    Write(Value),
}

#[derive(Default)]
pub struct Intake {
    #[cfg(unix)]
    review_drawn: bool,
    cleanup_sent: bool,
    source_job: Option<(Uuid, String)>,
    source_guard: bool,
    local_windows: bool,
    show_job: Option<String>,
    visible: bool,
    managed: Option<String>,
    uploads: bool,
    review: Option<Review>,
    container: bool,
    local: bool,
    supported: bool,
    writable: bool,
    remote: bool,
    torrent_account: bool,
    retired_account_write: bool,
    provider: bool,
    ask: bool,
    path: String,
    preview: Option<String>,
    expires: String,
    send: bool,
    finished: bool,
    groups: Vec<Group>,
    queues: Vec<(i32, String)>,
    queue: usize,
    mode: usize,
    editors: Editors,
    favorites: Vec<String>,
    default_folder: String,
    folder_style: FolderStyle,
    remember_folder: bool,
    folder_memory: Option<FolderMemory>,
    package_count: usize,
    container_notes: Vec<String>,
    link_limit_exceeded: bool,
    can_combine_packages: Option<bool>,
    // Remember the user's opt-out across fresh previews of this file.
    separate_packages: bool,
    // The Host binds grouping to the preview on the first submission.
    grouping_locked: bool,
    notice: String,
    pending: Option<(&'static str, usize)>,
    request_id: Option<String>,
    space_dirty: bool,
    space_queue: VecDeque<String>,
    inspected_override: bool,
    reads: VecDeque<usize>,
    writes: VecDeque<usize>,
    scroll: usize,
    max_scroll: usize,
    page: usize,
}
impl Intake {
    pub fn source_menu_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        let busy =
            (self.busy() && !self.inspecting()) || self.review.is_some() || self.cleanup_sent;
        let e = &mut self.editors;
        if self.visible
            && !busy
            && !self.container
            && self.source_job.is_none()
            && e.focus_source
            && let Some(menu) = e.source.menu_mut()
        {
            if e.source_menu_bar.event(menu, event) {
                cx.request_redraw_all();
                return true;
            }
        } else {
            e.source_menu_bar.clear();
        }
        false
    }

    fn reset(&mut self) {
        // Account state belongs to the connection, not to a single sheet.
        *self = Self {
            torrent_account: self.torrent_account,
            ..Self::default()
        };
    }
    /// The shell supplies the selected Host's readable, torrent-capable account.
    /// A newly available account must not implicitly release a private draft.
    pub fn set_torrent_account(&mut self, usable: bool) {
        self.torrent_account = usable;
        if !usable && !self.container {
            self.provider = false;
            self.invalidate_provider(
                "TorBox account unavailable. Check Options and inspect again.",
            );
        }
    }
    /// Authorization, cached file IDs and pending reads cannot cross keys.
    pub fn account_replaced(&mut self) {
        self.invalidate_provider("TorBox account changed. Inspect again.");
    }
    fn invalidate_provider(&mut self, reason: &str) {
        if !self.visible || self.finished {
            return;
        }
        if matches!(self.pending, Some((PROVIDER | IMPORT, _))) {
            self.retired_account_write = true;
        }
        if self.container {
            if self.review == Some(Review::Preview)
                || matches!(self.pending, Some((PREVIEW, _)))
                || self.preview.is_some() && !matches!(self.pending, Some((IMPORT, _)))
            {
                if matches!(self.pending, Some((PREVIEW, _))) {
                    self.retire();
                }
                if self.review == Some(Review::Preview) {
                    self.review = None;
                }
                self.preview = None;
                self.expires.clear();
                self.groups.clear();
                self.package_count = 0;
                self.container_notes.clear();
                self.link_limit_exceeded = false;
                self.can_combine_packages = None;
                self.notice = "TorBox account changed. Read the file again.".into();
            }
            return;
        }
        // A managed switch *to* TorBox is still a local row until confirmed.
        if !matches!(self.review, Some(Review::Route(_))) && !self.groups.iter().any(|g| g.provider)
        {
            return;
        }
        if matches!(self.pending, Some((CLASSIFY, _))) {
            self.retire();
        }
        self.reads.retain(|&i| !self.groups[i].provider);
        self.writes.retain(|&i| !self.groups[i].provider);
        if matches!(
            self.review,
            Some(Review::Route(_) | Review::ProviderRemoval | Review::Inspect)
        ) {
            self.review = None;
        }
        for (i, g) in self
            .groups
            .iter_mut()
            .enumerate()
            .filter(|(_, g)| g.provider)
        {
            // A sent write still owns its reply and cleanup outcome.
            if self.pending == Some((PROVIDER, i)) {
                continue;
            }
            *g = Group {
                name: if magnet(&g.input) {
                    "Magnet"
                } else {
                    "Torrent file"
                }
                .into(),
                input: std::mem::take(&mut g.input),
                provider: true,
                status: reason.into(),
                ..Default::default()
            };
        }
        self.notice = reason.into();
    }
    fn can_provider(&self) -> bool {
        self.remote && self.torrent_account
    }
    /// Screen generation alone cannot distinguish two reads in the same sheet.
    pub fn track_request(&mut self, id: &str) {
        if self.pending.is_some() {
            self.request_id = Some(id.into());
        }
    }
    pub fn current_request(&self, id: &str) -> bool {
        self.pending.is_some() && self.request_id.as_deref() == Some(id)
    }
    fn retire(&mut self) {
        self.pending = None;
        self.request_id = None;
    }
    fn inspecting(&self) -> bool {
        matches!(self.pending, Some((INSPECT | CLASSIFY, _))) || !self.reads.is_empty()
    }
    fn supersede_read(&mut self) {
        if self.inspecting() || matches!(self.pending, Some((SPACE | PREVIEW, _))) {
            self.retire();
            self.reads.clear();
            self.space_queue.clear();
            self.space_dirty = false;
            for g in &mut self.groups {
                g.enabled = false;
                g.listed = None;
                g.provider_token = None;
                g.local_proof = None;
                g.status = "Input changed. Inspect again.".into();
            }
            self.notice = "Input changed. Inspect again.".into();
        }
    }
    fn listed_source(&self) -> Option<Uuid> {
        let (source, _) = self.source_job.as_ref()?;
        let [group] = self.groups.as_slice() else {
            return None;
        };
        group.listed.filter(|listed| {
            listed != source
                && self.local
                && self.local_windows
                && self.source_guard
                && group.local_proof.is_some()
                && !group.provider
                && group.input == JOB_FILE
                && self.editors.source.text() == JOB_FILE
        })
    }
    fn review_inputs(&self, review: Review) -> Vec<&str> {
        match review {
            Review::Cleanup | Review::ProviderRemoval => vec![JOB_FILE],
            Review::Preview | Review::Send => vec![&self.path],
            Review::Route(i) => vec![&self.groups[i].input],
            Review::Inspect => self.groups.iter().map(|g| g.input.as_str()).collect(),
        }
    }
    fn review_problem(&self, review: Review) -> Option<&'static str> {
        let server = self.managed.as_deref()?;
        if server.is_empty() {
            return Some("The selected server has no display name. Select a named server first.");
        }
        if self.source_job.is_none()
            && !self.uploads
            && self.review_inputs(review).iter().any(|s| !magnet(s))
        {
            return Some("This server does not accept file uploads. No inputs were sent.");
        }
        None
    }
    fn begin(&mut self, review: Review) -> Option<Request> {
        if self.managed.is_some() || matches!(review, Review::Cleanup | Review::ProviderRemoval) {
            self.review = Some(review);
            self.scroll = 0;
            self.editors.caret = None;
            if review != Review::Send {
                self.notice.clear();
            }
            return None;
        }
        self.release(review)
    }
    // For a managed target these are local bridge inputs. The bridge must
    // substitute upload references before forwarding *any* local file path.
    fn release(&mut self, review: Review) -> Option<Request> {
        match review {
            Review::ProviderRemoval => {
                let [g] = self.groups.as_slice() else {
                    return None;
                };
                if !g.provider || !g.chosen() || g.provider_token.is_none() {
                    return None;
                }
                let (_, body) = g.add(self.common());
                self.request(PROVIDER, 0, body)
            }
            Review::Cleanup => {
                self.listed_source()?;
                self.cleanup_sent = true;
                self.request(
                    ADD,
                    0,
                    json!({"input":JOB_FILE,"onlyIfListed":true,"startMode":"later"}),
                )
            }
            Review::Preview => self.request(PREVIEW, 0, json!({"path":self.path})),
            Review::Send => {
                self.send = false;
                self.request(SEND, 0, json!({"path":self.path}))
            }
            Review::Inspect => {
                self.reads = (0..self.groups.len()).collect();
                self.next()
            }
            Review::Route(i) => {
                let g = &mut self.groups[i];
                *g = Group {
                    input: std::mem::take(&mut g.input),
                    provider: !g.provider,
                    ask: self.ask,
                    name: std::mem::take(&mut g.name),
                    ..Default::default()
                };
                self.reads.push_back(i);
                self.next()
            }
        }
    }
    fn expired(&self) -> bool {
        !self.expires.is_empty()
            && expiry(&self.expires).is_none_or(|at| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|now| now.as_secs() as i64 >= at)
            })
    }
    fn preview(&mut self, b: &Value) {
        self.link_limit_exceeded = b["ok"] == true && b["linkLimitExceeded"] == true;
        self.send = b["canSendToJd"] == true && b["previewId"].is_null();
        self.container_notes = items(&b["problems"])
            .iter()
            .map(|note| label(note, ""))
            .filter(|note| !note.is_empty())
            .collect();
        if b["ok"] != true {
            let fallback = if b["notSupported"] == true {
                "This container format isn't supported."
            } else {
                "Couldn't read this container. Check the file and try again."
            };
            self.notice = label(&b["error"], fallback);
            return;
        }
        self.preview = b["previewId"].as_str().map(str::to_owned);
        self.can_combine_packages = self.preview.as_ref().and(b["canCombinePackages"].as_bool());
        self.expires = label(&b["expiresAt"], "");
        self.package_count = items(&b["packages"]).len();
        let account_problem = !text(&b["accountProblem"]).is_empty();
        let mut groups = BTreeMap::new();
        for p in items(&b["packages"]) {
            if let Some(id) = index(&p["index"]) {
                let mut name = label(&p["name"], "Package");
                if p["hasArchivePassword"] == true {
                    name.push_str(" · This container states an archive password.")
                }
                let comment = label(&p["comment"], "");
                if !comment.is_empty() {
                    name.push_str(" · ");
                    name.push_str(&comment);
                }
                groups.insert(
                    id,
                    Group {
                        name,
                        open: true,
                        ..Default::default()
                    },
                );
            }
        }
        let mut ids = HashSet::new();
        for e in items(&b["entries"]) {
            let key = index(&e["packageIndex"])
                .filter(|k| groups.contains_key(k))
                .unwrap_or(i32::MAX);
            let g = groups.entry(key).or_insert_with(|| Group {
                name: "Not in a package".into(),
                open: true,
                ..Default::default()
            });
            let kind = text(&e["kind"]);
            let word = match kind {
                "magnet" => "Magnet",
                "hosterLink" => "Hoster through TorBox",
                "folderLink" => "Folder link",
                "undetermined" => "Check when adding",
                _ => "Unsupported",
            };
            let id = index(&e["entryId"]).filter(|i| ids.insert(*i));
            let enabled = self.preview.is_some()
                && !account_problem
                && id.is_some()
                && e["canAdd"] == true
                && word != "Unsupported";
            let chosen = enabled
                && kind != "undetermined"
                && !(kind == "hosterLink" && !text(&e["reason"]).is_empty());
            g.enabled |= enabled;
            g.rows.push(Row {
                id: id.unwrap_or(-1),
                name: label(&e["displayName"], &label(&e["displayHost"], "Link")),
                detail: word.into(),
                container_note: label(&e["reason"], ""),
                size: e["size"].as_u64(),
                enabled,
                selected: chosen,
                ..Default::default()
            });
        }
        self.groups = groups
            .into_values()
            .filter(|g| !g.rows.is_empty())
            .collect();
        self.notice = if account_problem {
            "Check the provider account in Options, then read the file again.".into()
        } else if self.groups.is_empty() {
            "No links found.".into()
        } else {
            String::new()
        };
    }
    fn outcomes(&mut self, b: &Value) {
        let results: BTreeMap<_, _> = items(&b["outcomes"])
            .iter()
            .filter_map(|o| Some((index(&o["entryId"])?, o)))
            .collect();
        // Only a complete set of explicit refusals permits a user retry.
        // Missing, duplicate or mixed outcomes must never replay a submission.
        if !self.retired_account_write
            && b["ok"] == false
            && !results.is_empty()
            && results.len() == items(&b["outcomes"]).len()
            && results.len() == self.chosen()
            && self
                .groups
                .iter()
                .flat_map(|g| &g.rows)
                .filter(|r| r.selected())
                .all(|r| {
                    results.get(&r.id).is_some_and(|o| {
                        o["ok"] == false && o["jobId"].is_null() && o["job"].is_null()
                    })
                })
        {
            for row in self.groups.iter_mut().flat_map(|g| &mut g.rows) {
                if let Some(outcome) = results.get(&row.id) {
                    row.container_note = label(&outcome["error"], "");
                }
            }
            self.notice = label(
                &b["error"],
                "No links added. Check the account and destination, then try again.",
            );
            return;
        }
        self.preview = None;
        let (mut added, mut existing, mut failed, mut unknown) = (0, 0, 0, 0);
        for r in self
            .groups
            .iter_mut()
            .flat_map(|g| &mut g.rows)
            .filter(|r| r.selected())
        {
            let outcome = results.get(&r.id);
            r.container_note = outcome.map_or_else(String::new, |o| {
                label(&o[if o["ok"] == true { "note" } else { "error" }], "")
            });
            r.detail = match outcome.and_then(|o| o["ok"].as_bool()) {
                Some(true) if outcome.is_some_and(|o| o["existing"] == true) => {
                    existing += 1;
                    "Already listed"
                }
                Some(true) => {
                    added += 1;
                    "Added"
                }
                Some(false) => {
                    failed += 1;
                    "Not added"
                }
                None => {
                    unknown += 1;
                    "Check download list"
                }
            }
            .into();
        }
        self.finished = true;
        if self.remember_folder
            && b["ok"] == true
            && added + existing > 0
            && self.destination().is_some()
        {
            self.folder_memory = Some(FolderMemory::Read);
        }
        self.notice = format!(
            "{added} added · {existing} already listed · {failed} failed · {unknown} unconfirmed. Check the download list."
        );
    }
    /// Only correlated responses belong here. On transport failure pass the
    /// original command and Value::Null; an uncertain write ends the batch.
    pub fn reply(&mut self, kind: &str, body: &Value) {
        let Some((command, i)) = self.pending else {
            return;
        };
        let result = match command {
            INSPECT => "torrent.inspectResult",
            CLASSIFY => "remote.classifyResult",
            PREVIEW => "remote.container.previewResult",
            ADD => "torrent.addResult",
            IMPORT => "remote.container.addResult",
            PROVIDER => "remote.addResult",
            SEND => "remote.container.sendResult",
            FOLDER => "host.folderPicked",
            SPACE => "folders.spaceResult",
            SETTINGS_GET | SETTINGS_UPDATE => "settings.result",
            _ => return,
        };
        if kind != command && kind != result && kind != "error" {
            return;
        }
        if matches!(command, INSPECT | CLASSIFY)
            && self.editors.source.text() != self.editors.reviewed
        {
            self.supersede_read();
            return;
        }
        self.retire();
        // Transport and protocol failures can carry ok:false too. They aren't
        // acknowledgements from the service that owns the write.
        let body = if kind == "error" && matches!(command, ADD | PROVIDER | IMPORT | SEND) {
            &Value::Null
        } else {
            body
        };
        match command {
            INSPECT => {
                let g = &mut self.groups[i];
                g.inspect(body);
                if self.source_job.is_some() && (g.enabled || g.listed.is_some()) {
                    if self.local_windows && self.source_guard {
                        g.local_proof = LocalSourceProof::from_inspection(body);
                    }
                    if g.local_proof.is_none() {
                        g.enabled = false;
                        g.status = if !self.local_windows {
                            "Only This PC on Windows can safely remove the original. No changes made."
                        } else if self.source_guard {
                            "Missing or invalid source proof. Inspect the download again."
                        } else {
                            "Update the Host to verify the source before adding or removing this copy."
                        }.into();
                    }
                }
                if self.inspected_override {
                    g.category.clear();
                }
                if self.space_dirty {
                    g.free = None;
                }
            }
            CLASSIFY => {
                let g = &mut self.groups[i];
                g.provider_token = None;
                g.classify(body);
                if self.local_windows && self.source_job.is_some() && g.enabled {
                    if body["kind"] != "torrentFile" {
                        g.enabled = false;
                        g.status = "Expected a completed torrent file.".into();
                    } else if !body["sourceToken"].is_null() {
                        g.provider_token = source_token(body);
                        if g.provider_token.is_none() {
                            g.enabled = false;
                            g.status = "Invalid source token. Inspect the file again.".into();
                        }
                    }
                }
            }
            PREVIEW => self.preview(body),
            IMPORT
                if kind != "error"
                    && body["ok"] == false
                    && body["outcomes"].as_array().is_some_and(Vec::is_empty) =>
            {
                self.preview = None;
                self.package_count = 0;
                self.container_notes.clear();
                self.link_limit_exceeded = false;
                self.can_combine_packages = None;
                self.groups.clear();
                self.expires.clear();
                self.notice = "No links added. Read the file again to refresh the preview.".into();
            }
            IMPORT => self.outcomes(body),
            SETTINGS_GET => {
                let fresh = &body["settings"];
                if body["ok"] == true
                    && let Some(revision) = fresh["revision"].as_u64()
                    && let Some(folder) = self.destination()
                    && fresh["lastDestinationDirectory"] != folder
                {
                    let mut settings = fresh.clone();
                    settings["lastDestinationDirectory"] = json!(folder);
                    self.folder_memory = Some(FolderMemory::Write(
                        json!({"settings":settings,"expectedRevision":revision}),
                    ));
                }
            }
            SPACE => {
                if !self.space_dirty && body["ok"] == true {
                    let dest = self.destination().map(str::to_owned);
                    let answers: BTreeMap<_, _> = items(&body["folders"])
                        .iter()
                        .map(|f| (text(&f["path"]), f))
                        .collect();
                    for g in &mut self.groups {
                        let path = dest.as_deref().unwrap_or(&g.category);
                        if !g.provider
                            && !path.is_empty()
                            && let Some(answer) = answers.get(path)
                        {
                            g.free = answer["freeBytes"].as_u64();
                            g.inside_container = answer["insideContainer"] == true;
                        }
                    }
                }
            }
            FOLDER => {
                if body["ok"] == true
                    && let Some(path) = body["path"].as_str()
                {
                    self.editors.dest.field_mut().set_text(path);
                    self.destination_changed();
                } else if body["cancelled"] != true {
                    self.notice = "Enter the destination directly.".into()
                }
            }
            SEND => {
                let status = text(&body["status"]);
                self.send = kind != "error"
                    && body["ok"] == false
                    && matches!(status, "notRunning" | "rejected");
                self.finished = !self.send;
                self.notice = match status {
                    "sent" if body["ok"] == true => "JDownloader accepted the file.",
                    "notRunning" if self.send => "Start JDownloader before sending the file.",
                    "rejected" if self.send => "JDownloader declined the file. You can try again.",
                    "invalidInput" if body["ok"] == false => {
                        "JDownloader could not use this file. Close and choose another container."
                    }
                    "timedOut" => "Timed out. Check JDownloader before sending again.",
                    _ => "No confirmation. Check JDownloader before sending again.",
                }
                .into()
            }
            ADD if self.cleanup_sent => {
                self.notice = match body["ok"].as_bool() {
                    Some(true) if body["existing"] == true && body["sourceRemoved"] == true => {
                        "Original download and .torrent file removed."
                    }
                    _ if body["sourceRemoved"] == false => {
                        "Copy not removed. Check the download list."
                    }
                    _ => "Removal unconfirmed. Check the download list.",
                }
                .into();
            }
            ADD | PROVIDER
                if self.groups.len() == 1
                    && self.source_job.is_none()
                    && !self.retired_account_write
                    && body["ok"] == false
                    && body["job"].is_null()
                    && body["existing"] != true =>
            {
                self.notice =
                    "Not added. Check the destination and settings, then try again.".into();
            }
            ADD | PROVIDER => {
                let g = &mut self.groups[i];
                g.enabled = false;
                g.open = false;
                g.status = match body["ok"].as_bool() {
                    Some(true) if body["existing"] == true => "Already listed",
                    Some(true) => "Added",
                    Some(false) => "Not added · check settings, destination and available space",
                    None => {
                        self.writes.clear();
                        "Unconfirmed · check the download list before trying again"
                    }
                }
                .into();
                if self.source_job.is_some() {
                    let guarded = if command == ADD {
                        g.local_proof.take().is_some()
                    } else {
                        g.provider_token.take().is_some()
                    };
                    let source = match (guarded, body["sourceRemoved"].as_bool()) {
                        (true, Some(true)) if body["ok"] == true => {
                            "Original download and .torrent file removed."
                        }
                        (false, _) | (_, Some(false)) => {
                            "Original download and .torrent file kept."
                        }
                        (true, _) => {
                            "Cleanup incomplete. Check the original download and .torrent file."
                        }
                    };
                    g.status = match body["ok"].as_bool() {
                        Some(true) => format!("{} · {source}", g.status),
                        Some(false) => format!("Not added · {source}"),
                        None => "Unconfirmed. Check the download list and original .torrent file."
                            .into(),
                    };
                }
                if self.writes.is_empty() {
                    self.finished = true;
                    self.notice = g.status.clone();
                    self.scroll = 0;
                }
            }
            _ => {}
        }
    }
    #[cfg(all(unix, test))]
    pub(crate) fn review_text(&self) -> &str {
        self.editors.source.text()
    }
    pub(crate) fn container_visible(&self) -> bool {
        self.visible && self.container
    }
    pub(crate) fn container_check(&self, key: &str) -> Option<(String, Option<bool>)> {
        if !self.container_visible() {
            return None;
        }
        if let Some(i) = key.strip_prefix("intake.group.") {
            let i = i.parse::<usize>().ok()?;
            let g = self.groups.get(i)?;
            let checked = (!g.chosen() || g.all()).then_some(g.chosen());
            return Some((format!("Group {}: {}", i + 1, g.name), checked));
        }
        let (i, j) = key.strip_prefix("intake.row.")?.split_once('.')?;
        let (i, j) = (i.parse::<usize>().ok()?, j.parse::<usize>().ok()?);
        let row = self.groups.get(i)?.rows.get(j)?;
        // The row name may be a private URL. Identify it by position only.
        Some((
            format!("Group {}, link {}", i + 1, j + 1),
            Some(row.selected()),
        ))
    }
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn take_show_job(&mut self) -> Option<String> {
        self.show_job.take()
    }
    pub fn open_as_torrent(
        &mut self,
        job: &Value,
        settings: &Value,
        hello: &Value,
    ) -> Option<Request> {
        if self.visible || self.pending.is_some() || !opens_as_torrent(job) {
            return None;
        }
        let id = job_id(&job["id"])?;
        self.open("torrent-add", "", settings, hello);
        self.source_job = Some((id, text(&job["finalFilePath"]).into()));
        self.editors.focus_source = false;
        self.read(JOB_FILE)
    }
    /// Revalidate against the same connection's live jobs immediately before sending.
    /// True means send directly, never through the desktop.file upload bridge.
    /// On Err, deliver a correlated error and do not send anything.
    #[allow(clippy::result_unit_err)]
    pub fn resolve_job_input(
        &self,
        jobs: &[Value],
        kind: &str,
        body: &mut Value,
    ) -> Result<bool, ()> {
        let key = if kind == CLASSIFY { "text" } else { "input" };
        if kind == ADD
            && (body.get("fromJobId").is_some()
                || body.get("expectedSourceHash").is_some()
                || body.get("sourceToken").is_some())
        {
            return Err(());
        }
        let Some((id, path)) = &self.source_job else {
            #[cfg(unix)]
            if self.managed.is_none() {
                let container = matches!(kind, PREVIEW | SEND);
                if container || matches!(kind, INSPECT | CLASSIFY | ADD | PROVIDER) {
                    let value = body[if container { "path" } else { key }]
                        .as_str()
                        .ok_or(())?;
                    if (container || !magnet(value))
                        && !(file(value, container) && local_source(value))
                    {
                        return Err(());
                    }
                }
            }
            if body[key] == JOB_FILE {
                return Err(());
            }
            return Ok(false);
        };
        if matches!(kind, FOLDER | SPACE) {
            return Ok(false);
        }
        if !matches!(self.pending, Some((command, 0)) if command == kind)
            || !jobs.iter().any(|j| {
                job_id(&j["id"]) == Some(*id)
                    && opens_as_torrent(j)
                    && text(&j["finalFilePath"]) == path
            })
        {
            return Err(());
        }
        if body[key] != JOB_FILE {
            return Err(());
        }
        if self.cleanup_sent {
            let listed = self.listed_source().ok_or(())?;
            if kind != ADD
                || body["onlyIfListed"] != true
                || body["startMode"] != "later"
                || !jobs
                    .iter()
                    .any(|j| job_id(&j["id"]) == Some(listed) && j["torrent"].is_object())
            {
                return Err(());
            }
        }
        match kind {
            INSPECT | ADD => {
                if kind == ADD {
                    let [g] = self.groups.as_slice() else {
                        return Err(());
                    };
                    if !self.local_windows
                        || !self.source_guard
                        || g.provider
                        || g.input != JOB_FILE
                        || (!self.cleanup_sent && !g.chosen())
                    {
                        return Err(());
                    }
                    let proof = g.local_proof.as_ref().ok_or(())?;
                    body["expectedSourceHash"] = json!(proof.hash);
                    body["sourceToken"] = json!(proof.token);
                }
                body["fromJobId"] = json!(id.to_string());
                body[key] = json!("");
            }
            CLASSIFY | PROVIDER => {
                if body.get("fromJobId").is_some() || body.get("sourceToken").is_some() {
                    return Err(());
                }
                if self.local_windows {
                    if kind == CLASSIFY {
                        body["fromJobId"] = json!(id.to_string());
                    } else if let Some(token) = &self.groups[0].provider_token {
                        body["fromJobId"] = json!(id.to_string());
                        body["sourceToken"] = json!(token);
                    }
                }
                body[key] = json!(path);
            }
            _ => return Err(()),
        }
        Ok(true)
    }
    pub fn caret(&self) -> Option<Rect> {
        self.editors
            .caret
            .filter(|_| self.visible && (!self.busy() || self.inspecting()))
    }
    fn torrent_settings(&mut self, settings: &Value, hello: &Value) {
        self.source_guard = items(&hello["capabilities"])
            .iter()
            .any(|v| v == "torrentSourceGuard");
        self.supported = items(&hello["capabilities"])
            .iter()
            .any(|v| v == "torrents");
        self.local = self.supported && settings["torrentsEnabled"] != false;
        self.writable = false;
        if self.supported && !self.local && self.managed.is_none() {
            let mut model = crate::settings_model::SettingsModel::default();
            model.load(hello, settings, false);
            self.writable = model.allowed("torrentsEnabled");
        }
    }
    fn disabled_reason(&self) -> Option<&'static str> {
        if self.container || self.local || self.provider {
            return None;
        }
        Some(
            match (self.managed.is_some(), self.supported, self.writable) {
                (true, false, _) => "This server does not support torrents.",
                (true, true, _) => "Torrents are off on this server. Enable them on the server.",
                (false, false, _) => "This Host does not support torrents.",
                (false, true, false) => "Torrents are off on this PC. Settings are read-only.",
                (false, true, true) => {
                    "Torrents are off on this PC. Enable them in Options → Torrents."
                }
            },
        )
    }
    /// The shell handles `intake.options` by layering local Options above this draft.
    pub fn can_open_options(&self) -> bool {
        self.visible && self.writable && self.disabled_reason().is_some() && !self.busy()
    }
    /// Refresh from the committed This PC snapshot. Never send on return from Options.
    pub fn resume_options(&mut self, settings: &Value, hello: &Value) {
        if !self.can_open_options() || hello["managed"] == true {
            return;
        }
        self.torrent_settings(settings, hello);
        if self.local {
            self.ask = settings["torrentChooseFiles"] != false;
            // Keep the groups for resolving private placeholders, even after edits.
            self.editors.reviewed.clear();
            for group in &mut self.groups {
                group.provider = false;
                group.status = "Waiting for inspection".into();
            }
            self.notice = "Torrents enabled. Inspect to continue.".into();
        }
    }
    pub fn open(
        &mut self,
        id: &str,
        input: &str,
        settings: &Value,
        hello: &Value,
    ) -> Option<Request> {
        if self.visible
            || self.pending.is_some()
            || !matches!(id, "torrent-add" | "container-import")
        {
            return None;
        }
        let has = |cap: &str| items(&hello["capabilities"]).iter().any(|v| v == cap);
        let default = index(&settings["defaultQueueId"]).unwrap_or_default();
        *self = Self {
            visible: true,
            local_windows: hello["hostKind"] == "windows" && hello["managed"] != true,
            managed: (hello["managed"] == true).then(|| text(&hello["serverName"]).to_owned()),
            uploads: has("uploads"),
            container: id == "container-import",
            remote: has("remote"),
            ask: settings["torrentChooseFiles"] != false,
            torrent_account: self.torrent_account,
            provider: has("remote")
                && self.torrent_account
                && settings["torrentRoute"] == "provider",
            default_folder: label(&settings["defaultDownloadDirectory"], ""),
            folder_style: FolderStyle::for_host(hello, text(&settings["defaultDownloadDirectory"])),
            // Web-scoped settings writes preserve the Host's own folder history.
            remember_folder: hello["managed"] != true
                && has("settings")
                && has("settingsCompareAndSwap"),
            favorites: items(&settings["favoriteFolders"])
                .iter()
                .map(|folder| label(&folder["path"], ""))
                .filter(|s| !s.is_empty())
                .collect(),
            queues: items(&settings["queues"])
                .iter()
                .filter_map(|q| Some((index(&q["id"])?, label(&q["name"], "Queue"))))
                .collect(),
            ..Self::default()
        };
        if self.queues.is_empty() {
            self.queues.push((default, "Main queue".into()))
        }
        self.queue = self
            .queues
            .iter()
            .position(|q| q.0 == default)
            .unwrap_or_default();
        self.editors.focus_source = !self.container;
        if !self.container {
            self.torrent_settings(settings, hello);
        } else if !self.remote {
            self.notice = "Host does not support container imports.".into();
            return None;
        } else {
            let last = text(&settings["lastDestinationDirectory"]);
            if self.folder_style.accepts(last) {
                self.editors.dest.field_mut().set_text(last);
            }
        }
        if self.container && input.trim().is_empty() {
            if self.managed.is_some() && !self.uploads {
                self.notice = "This server does not accept container uploads.".into();
                return None;
            }
            return self.action("intake.pick");
        }
        self.read(input)
    }
    fn read(&mut self, input: &str) -> Option<Request> {
        if self.source_job.is_some() && input != JOB_FILE {
            return None;
        }
        let mut seen = HashSet::new();
        let lines: Vec<_> = input
            .lines()
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty() && seen.insert(*s))
            .take(101)
            .collect();
        if lines.is_empty() {
            return None;
        }
        if self.container {
            if !self.remote || lines.len() != 1 || !file(lines[0], true) {
                self.notice = "Choose one local .dlc, .ccf or .rsdf file.".into();
                return None;
            }
            if self.path != lines[0] {
                self.separate_packages = false;
            }
            self.path = lines[0].into();
            self.link_limit_exceeded = false;
            self.container_notes.clear();
            self.can_combine_packages = None;
            self.grouping_locked = false;
            self.groups.clear();
            self.preview = None;
            self.package_count = 0;
            self.send = false;
            self.expires.clear();
            self.scroll = 0;
            return self.begin(Review::Preview);
        }
        if self.source_job.is_none()
            && (lines.len() > 100
                || lines
                    .iter()
                    .any(|s| s.len() > 65536 || !(magnet(s) || file(s, false))))
        {
            self.notice = "Use up to 100 magnets or local .torrent paths, one per line.".into();
            return None;
        }
        self.groups.clear();
        self.scroll = 0;
        for s in lines {
            self.groups.push(Group {
                input: s.into(),
                ask: self.ask,
                provider: self.provider || (!self.local && self.can_provider()),
                name: if magnet(s) { "Magnet" } else { "Torrent file" }.into(),
                status: if self.disabled_reason().is_some() {
                    "Not inspected".into()
                } else {
                    "Waiting for inspection".into()
                },
                ..Default::default()
            });
        }
        self.editors.reviewed = self
            .groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                if magnet(&g.input) && !public_magnet(&g.input) {
                    format!("[Private magnet {}]", i + 1)
                } else {
                    g.input.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.editors.source.set_text(&self.editors.reviewed);
        if !self.local && !self.provider {
            self.notice.clear();
            return None;
        }
        self.begin(Review::Inspect)
    }
    fn request(&mut self, kind: &'static str, i: usize, body: Value) -> Option<Request> {
        self.request_id = None;
        self.pending = Some((kind, i));
        if kind != SPACE {
            self.notice.clear();
        }
        Some((kind.into(), body))
    }
    fn destination(&self) -> Option<&str> {
        let s = self.editors.dest.text().trim();
        (!s.is_empty()).then_some(s)
    }
    fn invalid_container_destination(&self) -> bool {
        self.container
            && self
                .destination()
                .is_some_and(|path| !self.folder_style.accepts(path))
    }
    fn destination_changed(&mut self) {
        if self.container {
            return;
        }
        // Coalesce edits behind an in-flight measurement. Never re-upload a
        // torrent or reset the file choices just to measure a folder.
        self.space_dirty = true;
        self.space_queue.clear();
        for g in &mut self.groups {
            g.free = None;
            g.inside_container = false;
        }
    }
    fn next_space(&mut self) -> Option<Request> {
        if self.space_dirty {
            self.space_dirty = false;
            let dest = self.destination();
            let mut seen = HashSet::new();
            self.space_queue = self
                .groups
                .iter()
                .filter(|g| g.enabled && !g.provider)
                .map(|g| dest.unwrap_or(&g.category))
                .filter(|path| !path.is_empty() && seen.insert(*path))
                .map(str::to_owned)
                .collect();
        }
        if self.space_queue.is_empty() {
            return None;
        }
        // Host caps folders.space at 64 paths per request.
        let paths: Vec<_> = self
            .space_queue
            .drain(..self.space_queue.len().min(64))
            .collect();
        self.request(SPACE, 0, json!({"paths":paths}))
    }
    fn common(&self) -> Value {
        json!({"destination":self.destination(),"queueId":self.queues[self.queue].0,"startMode":MODES[self.mode].0})
    }
    fn next(&mut self) -> Option<Request> {
        if let Some(i) = self.reads.pop_front() {
            let g = &self.groups[i];
            if !self.local || g.provider {
                if !self.can_provider() {
                    self.reads.clear();
                    self.notice = "A TorBox account with torrent support is required.".into();
                    return None;
                }
                return self.request(CLASSIFY, i, json!({"text":g.input,"withFiles":true}));
            }
            self.inspected_override = self.destination().is_some();
            return self.request(
                INSPECT,
                i,
                json!({"input":g.input,"destination":self.destination()}),
            );
        }
        let Some(i) = self.writes.pop_front() else {
            return self.next_space();
        };
        let (kind, body) = self.groups[i].add(self.common());
        self.request(if kind == ADD { ADD } else { PROVIDER }, i, body)
    }
    fn chosen(&self) -> usize {
        if self.container {
            self.groups
                .iter()
                .flat_map(|g| &g.rows)
                .filter(|r| r.selected())
                .count()
        } else {
            self.groups.iter().filter(|g| g.chosen()).count()
        }
    }
    pub fn action(&mut self, id: &str) -> Option<Request> {
        if !self.visible {
            return None;
        }
        if id == "intake.cancel" {
            self.reset();
            return None;
        }
        if id == "intake.next" && self.finished && self.pending.is_none() {
            // Import is already complete. Save only against fresh settings on this Host.
            return match self.folder_memory.take()? {
                FolderMemory::Read => self.request(SETTINGS_GET, 0, json!({})),
                FolderMemory::Write(settings) => self.request(SETTINGS_UPDATE, 0, settings),
            };
        }
        if id == "intake.stop" && matches!(self.pending, Some((SEND, _))) {
            self.retire();
            self.finished = true;
            self.notice =
                "Stopped waiting. Check JDownloader; the request may still complete.".into();
            return None;
        }
        if self.container && self.review.is_none() && matches!(id, "intake.first" | "intake.last") {
            self.scroll = if id == "intake.first" {
                0
            } else {
                self.max_scroll
            };
            return None;
        }
        if id == "intake.up" || id == "intake.down" {
            self.scroll = if id == "intake.up" {
                self.scroll.saturating_sub(self.page)
            } else {
                (self.scroll + self.page).min(self.max_scroll)
            };
            return None;
        }
        if id == "intake.read" && (self.inspecting() || matches!(self.pending, Some((PREVIEW, _))))
        {
            self.supersede_read();
        }
        if matches!(self.pending, Some((SPACE, _))) {
            if matches!(
                id,
                "intake.read" | "intake.pick" | "intake.add" | "intake.browse" | "intake.cleanup"
            ) || id.starts_with("intake.route.")
            {
                self.retire();
                self.space_queue.clear();
                self.space_dirty = false;
            } else if id == "intake.next" {
                return None;
            }
        }
        if self.pending.is_some_and(|(kind, _)| kind != SPACE) || self.finished {
            return None;
        }
        if let Some(review) = self.review {
            if matches!(
                review,
                Review::Cleanup | Review::ProviderRemoval | Review::Send
            ) && id == "intake.keep"
            {
                self.review = None;
                return None;
            }
            let confirm = match review {
                Review::Cleanup => "intake.remove-copy",
                Review::ProviderRemoval => "intake.add-remove",
                _ => "intake.confirm",
            };
            if id != confirm || self.review_problem(review).is_some() {
                return None;
            }
            if !self.container && self.editors.source.text() != self.editors.reviewed {
                return None;
            }
            self.review = None;
            self.scroll = 0;
            return self.release(review);
        }
        if id == "intake.next" {
            return self.next();
        }
        if !self.reads.is_empty() || !self.writes.is_empty() {
            return None;
        }
        if let Some(raw) = id.strip_prefix("intake.show.") {
            let listed = Uuid::parse_str(raw).ok()?;
            if !self.container
                && self.editors.source.text() == self.editors.reviewed
                && self.groups.iter().any(|g| g.listed == Some(listed))
            {
                self.reset();
                self.show_job = Some(listed.to_string());
            }
            return None;
        }
        if self.cleanup_sent {
            return None;
        }
        if id == "intake.cleanup" && self.listed_source().is_some() {
            return self.begin(Review::Cleanup);
        }
        if !self.container
            && self.editors.source.text() != self.editors.reviewed
            && (matches!(id, "intake.add" | "intake.provider") || id.starts_with("intake.route."))
        {
            self.notice = "Inspect the edited input first.".into();
            return None;
        }
        match id {
            "intake.pick"
                if self.source_job.is_none() && (self.managed.is_none() || self.uploads) =>
            {
                let picked = pick(self.container);
                if picked.is_empty() && self.container && self.path.is_empty() {
                    self.reset();
                    return None;
                }
                return self.read(&picked);
            }
            "intake.read" => {
                let source = if self.container {
                    self.path.clone()
                } else {
                    // Resolve only intact private placeholders from this review.
                    self.editors
                        .source
                        .text()
                        .lines()
                        .map(|line| {
                            let marker = line.trim();
                            marker
                                .strip_prefix("[Private magnet ")
                                .and_then(|s| s.strip_suffix(']'))
                                .and_then(|s| s.parse::<usize>().ok()?.checked_sub(1))
                                .and_then(|i| self.groups.get(i))
                                .filter(|g| magnet(&g.input) && !public_magnet(&g.input))
                                .map_or(line, |g| g.input.as_str())
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                return self.read(&source);
            }
            "intake.browse" if self.managed.is_none() => {
                return self.request(FOLDER, 0, json!({"initialPath":self.destination()}));
            }
            "intake.favorite" => {
                let next = self
                    .favorites
                    .iter()
                    .position(|f| Some(f.as_str()) == self.destination())
                    .map_or(0, |i| i + 1);
                let path = self.favorites.get(next).map_or("", String::as_str);
                self.editors.dest.field_mut().set_text(path);
                self.destination_changed();
                if self.pending.is_none() {
                    return self.next_space();
                }
            }
            "intake.all" | "intake.none" => {
                for g in &mut self.groups {
                    g.select(id == "intake.all")
                }
            }
            "intake.mode" => self.mode = (self.mode + 1) % MODES.len(),
            "intake.queue" => self.queue = (self.queue + 1) % self.queues.len(),
            "intake.package"
                if self.can_combine_packages == Some(true) && !self.grouping_locked =>
            {
                self.separate_packages = !self.separate_packages;
            }
            "intake.provider" if self.needs_provider_choice() => {
                self.provider = true;
                for g in &mut self.groups {
                    g.provider = true;
                }
                return self.begin(Review::Inspect);
            }
            "intake.send" if self.container && self.send => {
                return self.begin(Review::Send);
            }
            "intake.add" if self.chosen() > 0 => {
                if self.container {
                    if self.expired() {
                        self.notice = "Preview expired. Read the file again.".into();
                        return None;
                    }
                    if self.invalid_container_destination() {
                        return None;
                    }
                    let preview = self.preview.as_ref()?;
                    let ids: Vec<_> = self
                        .groups
                        .iter()
                        .flat_map(|g| &g.rows)
                        .filter(|r| r.selected())
                        .map(|r| r.id)
                        .collect();
                    let mut body = self.common();
                    body["previewId"] = json!(preview);
                    body["entryIds"] = json!(ids);
                    if self.can_combine_packages == Some(true) {
                        body["keepAsOnePackage"] = json!(!self.separate_packages);
                        self.grouping_locked = true;
                    }
                    body["approveUncached"] = json!(true);
                    return self.request(IMPORT, 0, body);
                }
                if self.groups.iter().any(|g| g.provider_token.is_some()) {
                    return self.begin(Review::ProviderRemoval);
                }
                self.writes = (0..self.groups.len())
                    .filter(|&i| self.groups[i].chosen())
                    .collect();
                return self.next();
            }
            _ => {
                let mut parts = id.strip_prefix("intake.")?.split('.');
                let op = parts.next()?;
                let i = parts.next()?.parse::<usize>().ok()?;
                let g = self.groups.get_mut(i)?;
                if !g.enabled && op != "route" {
                    return None;
                }
                match op {
                    "previous" => g.first_file = g.first_file.saturating_sub(5),
                    "more" => g.first_file = (g.first_file + 5).min(g.rows.len().saturating_sub(5)),
                    "group" => g.select(!g.all()),
                    "expand" => g.open = !g.open,
                    "ask" if g.rows.is_empty() => g.ask = !g.ask,
                    "route"
                        if self.remote && self.torrent_account && self.local && !self.container =>
                    {
                        return self.begin(Review::Route(i));
                    }
                    "row" | "priority" => {
                        let row = g.rows.get_mut(parts.next()?.parse::<usize>().ok()?)?;
                        if op == "priority" && !self.container && !g.provider && row.enabled {
                            row.cycle_priority()
                        } else {
                            row.select(!row.selected())
                        }
                    }
                    _ => {}
                }
            }
        }
        None
    }
    fn needs_provider_choice(&self) -> bool {
        !self.container
            && !self.local
            && self.can_provider()
            && !self.provider
            && !self.groups.is_empty()
    }
}
