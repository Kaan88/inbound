//! Alternative B list strip. Keep the rail key for painting; resolve custom
//! category names to Host IDs once before filtering a snapshot.
use crate::list::List;
use mdshared_ui::{
    gfx::{
        Face::{Semibold, Ui},
        Painter, Rect, mix, rgb,
    },
    glyph,
};
use serde_json::Value;
use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};

const BUILT_INS: [&str; 6] = [
    "Compressed",
    "Documents",
    "Music",
    "Programs",
    "Video",
    "Other",
];

fn text<'a>(job: &'a Value, key: &str) -> &'a str {
    job[key].as_str().unwrap_or_default()
}

fn custom(settings: &Value) -> impl Iterator<Item = (&str, &str)> {
    settings["customCategories"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| (text(c, "name").trim(), text(c, "id")))
        .filter(|(name, id)| !name.is_empty() && !id.is_empty())
}

pub fn categories(settings: &Value) -> Vec<String> {
    let mut names = BUILT_INS.map(String::from).to_vec();
    for (name, _) in custom(settings) {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            names.push(name.to_owned());
        }
    }
    names
}

pub fn resolve_key<'a>(settings: &Value, active: &'a str) -> Cow<'a, str> {
    if let Some(label) = active.strip_prefix("cat:")
        && !BUILT_INS.contains(&label)
        && let Some((_, id)) = custom(settings).find(|(name, _)| *name == label)
    {
        return Cow::Owned(format!("cat:{id}"));
    }
    Cow::Borrowed(active)
}

// FileCategories.For is the fallback only for older snapshots with no categoryId.
fn inferred_category(file: &str) -> &'static str {
    let ext = file.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext.to_ascii_lowercase().as_str() {
        "zip" | "7z" | "rar" | "gz" | "gzip" | "bz2" | "tar" | "xz" | "zst" | "iso" | "cab"
        | "ace" | "arj" | "lzh" => "compressed",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "epub"
        | "odt" | "ods" | "odp" | "csv" => "documents",
        "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "wma" | "opus" | "aif" | "ra" => "music",
        "exe" | "msi" | "apk" | "msix" | "appx" | "bat" | "cmd" | "deb" | "rpm" | "dmg" | "pkg" => {
            "programs"
        }
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "flv" | "ts"
        | "3gp" | "rm" | "rmvb" => "video",
        _ => "other",
    }
}

// System.Text.Json DateTimeOffset, including fractional seconds and non-UTC hosts.
fn started_at(s: &str) -> Option<f64> {
    let part = |a, b| s.get(a..b)?.parse::<i64>().ok();
    let year = part(0, 4)?;
    let month = part(5, 7)?;
    let before = |y: i64| y * 365 + y / 4 - y / 100 + y / 400;
    let days = before(year - 1) - before(1969)
        + [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334].get((month - 1) as usize)?
        + i64::from(month > 2 && before(year) - before(year - 1) == 366)
        + part(8, 10)?
        - 1;
    let tail = s.get(17..)?;
    let end = tail.find(['Z', '+', '-']).unwrap_or(tail.len());
    let offset = match tail.as_bytes().get(end) {
        Some(sign @ (b'+' | b'-')) => {
            let minutes = part(18 + end, 20 + end)? * 60 + part(21 + end, 23 + end)?;
            if *sign == b'-' { -minutes } else { minutes }
        }
        _ => 0,
    };
    Some(
        ((days * 1440 + part(11, 13)? * 60 + part(14, 16)? - offset) * 60) as f64
            + tail[..end].parse::<f64>().ok()?,
    )
}

fn torrent_matches(job: &Value, key: &str) -> bool {
    let t = &job["torrent"];
    if !t.is_object() {
        return false;
    }
    let state = text(job, "state");
    let seeding = state == "completed" && t["seeding"] == true;
    let stopped = matches!(state, "paused" | "failed" | "cancelled" | "completed") && !seeding;
    let choosing = t["hasMetadata"] == true && t["awaitingFileChoice"] == true;
    let running = matches!(state, "connecting" | "downloading" | "verifying");
    let receiving = job["bytesPerSecond"].as_f64().unwrap_or_default() >= 1.;
    match key {
        "downloading" => !seeding && !stopped,
        "seeding" => seeding,
        "stopped" => stopped,
        "checking" => t["checking"] == true,
        "stalled" => {
            matches!(state, "connecting" | "downloading")
                && !choosing
                && t["checking"] != true
                && !receiving
                && ["peers", "seeds"]
                    .iter()
                    .all(|&k| t[k].as_i64().unwrap_or_default() <= 0)
                && started_at(text(job, "startedAt")).is_none_or(|start| {
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs_f64()
                        - start
                        >= 60.
                })
        }
        "active" => {
            running && receiving
                || (running || seeding) && t["uploadRate"].as_f64().unwrap_or_default() >= 1.
        }
        "files" => choosing && !matches!(state, "completed" | "cancelled"),
        "completed" => state == "completed" && !seeding,
        "errored" => state == "failed" || state == "paused" && job["failure"]["kind"] == "diskFull",
        _ => false,
    }
}

fn password(job: &Value) -> bool {
    job["needsPassword"] == true
        || job["archive"]["needsPassword"] == true
        || matches!(
            text(&job["archive"], "failureKind"),
            "passwordRequired" | "wrongPassword"
        )
        || job["archiveText"] == "Password needed"
}

fn in_view(job: &Value, active: &str) -> bool {
    let state = text(job, "state");
    // RemoteJobDto waiting rows are distinct from local JobDto downloads
    // supplied by a provider (isRemote/remoteProvider).
    if let Some(provider) = job["provider"].as_str() {
        return !matches!(state, "localStarted" | "removed")
            && (active == "all" || active == "waitTB" && provider.eq_ignore_ascii_case("torbox"));
    }
    if job["firstVolume"].is_string() {
        return active == "extractions"
            || active == "pwd" && password(job)
            || active == "all" && job["jobIds"].as_array().is_none_or(Vec::is_empty);
    }
    local_view(job, state, active)
}

fn local_view(job: &Value, state: &str, active: &str) -> bool {
    match active {
        "all" => true,
        "unf" => !matches!(state, "completed" | "cancelled"),
        "unf:active" => matches!(
            state,
            "connecting" | "downloading" | "verifying" | "retryWaiting"
        ),
        "unf:queued" => matches!(state, "queued" | "paused"),
        "unf:failed" => state == "failed",
        "attention" => state == "failed" || password(job) || job["archive"]["state"] == "failed",
        "fromTB" => text(job, "remoteProvider").eq_ignore_ascii_case("torbox"),
        "completed" => state == "completed",
        "tor" => job["torrent"].is_object(),
        "pwd" => password(job),
        "extractions" => {
            job["archive"].is_object() || !text(job, "archiveText").is_empty() || password(job)
        }
        _ if active.starts_with("tor:") => torrent_matches(job, &active[4..]),
        _ if active.starts_with("cat:") => {
            let id = job["categoryId"]
                .as_str()
                .unwrap_or_else(|| inferred_category(text(job, "fileName")));
            id.eq_ignore_ascii_case(&active[4..]) || job["categoryName"] == active[4..]
        }
        _ => false,
    }
}

// Fold the current snapshot once, without caching time-dependent torrent state.
pub(crate) fn rail_counts<'a>(
    jobs: &[Value],
    provider: &[Value],
    settings: &Value,
    keys: impl Iterator<Item = &'a str>,
    standalone: usize,
) -> Vec<(&'a str, usize)> {
    let mut counts: Vec<_> = keys
        .map(|key| {
            (
                key,
                match key {
                    "all" | "extractions" => standalone,
                    "waitTB" => provider.iter().filter(|j| in_view(j, key)).count(),
                    _ => 0,
                },
            )
        })
        .collect();
    let mut common = Vec::new();
    let mut torrents = Vec::new();
    let mut categories = Vec::new();
    for (key, n) in &mut counts {
        if *key == "waitTB" {
            continue;
        }
        if key.starts_with("cat:") {
            categories.push((resolve_key(settings, key), n));
        } else if key.starts_with("tor:") {
            torrents.push((*key, n));
        } else {
            common.push((*key, n));
        }
    }
    for job in jobs {
        let state = text(job, "state");
        if job["provider"].is_string() || job["firstVolume"].is_string() {
            for (key, n) in &mut common {
                **n += usize::from(in_view(job, key));
            }
            continue;
        }
        for (key, n) in &mut common {
            **n += usize::from(local_view(job, state, key));
        }
        if job["torrent"].is_object() {
            for (key, n) in &mut torrents {
                **n += usize::from(local_view(job, state, key));
            }
        }
        let id = job["categoryId"]
            .as_str()
            .unwrap_or_else(|| inferred_category(text(job, "fileName")));
        let label = job["categoryName"].as_str();
        for (key, n) in &mut categories {
            **n += usize::from(id.eq_ignore_ascii_case(&key[4..]) || label == Some(&key[4..]));
        }
    }
    counts
}

pub fn matches(job: &Value, active: &str, query: &str) -> bool {
    if !in_view(job, active) {
        return false;
    }
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let needle = query.to_lowercase();
    let contains = |s: &str| s.to_lowercase().contains(&needle);
    [
        "fileName",
        "description",
        "detailText",
        "statusNote",
        "archiveText",
        "name",
        "stateText",
        "status",
    ]
    .iter()
    .any(|&key| contains(text(job, key)))
        || contains(text(&job["failure"], "message"))
        || contains(text(&job["archive"], "stateText"))
        || contains(text(&job["torrent"], "infoHash"))
        || (job["description"].is_null() && contains(text(job, "pageUrl")))
        || (job["addressHidden"] != true && job["isRemote"] != true && contains(text(job, "url")))
}

// TorrentListRules.SubTags, in sidebar order. The first three are permanent.
pub const TORRENT_VIEWS: [(&str, &str); 9] = [
    ("tor:downloading", "Downloading"),
    ("tor:seeding", "Seeding"),
    ("tor:stopped", "Stopped"),
    ("tor:active", "Active"),
    ("tor:stalled", "Stalled"),
    ("tor:checking", "Checking"),
    ("tor:files", "Waiting for files"),
    ("tor:completed", "Completed"),
    ("tor:errored", "Failed"),
];

fn title(key: &str) -> Cow<'_, str> {
    Cow::Borrowed(match key {
        "all" => "All Downloads",
        "unf" => "Unfinished",
        "unf:active" => "Active",
        "unf:queued" => "Queued",
        "unf:failed" => "Failed",
        "attention" => "Needs attention",
        "fromTB" => "From TorBox",
        "completed" => "Completed",
        "tor" => "Torrents",
        "extractions" => "Extractions",
        "waitTB" => "Waiting for TorBox",
        "pwd" => "Needs password",
        "queues" => "Queues",
        _ if key.starts_with("tor:") => {
            let label = TORRENT_VIEWS
                .iter()
                .find(|(id, _)| *id == key)
                .map_or(&key[4..], |(_, name)| *name);
            return Cow::Owned(format!("Torrents — {label}"));
        }
        _ => key.strip_prefix("cat:").unwrap_or(key),
    })
}

const CHIPS: [(&str, &str); 4] = [
    ("all", "All"),
    ("unf:active", "Active"),
    ("unf:queued", "Queued"),
    ("attention", "Needs attention"),
];

/// Contextual strip action ID for removing completed entries from the list
/// without deleting downloaded files on disk.
pub const REMOVE_COMPLETED: &str = "strip.remove";

const COLUMNS_ICON: &str = "M2 2h12v12H2zM6 2v12M10 2v12";
const STRIP_H: f32 = 40.;
const BTN_H: f32 = 27.;
const ROW_STEP: f32 = 32.;
const PAD_X: f32 = 10.;
const CHIP_GAP: f32 = 5.;
const ACTION_GAP: f32 = 4.;
const ICON_BTN_W: f32 = 28.;
const MIN_SECTION_GAP: f32 = 10.;
const MAX_REMOVE_SELECTION: usize = 4096;

/// Optional inputs for desktop integration with [`draw_with_options`].
#[derive(Default)]
pub struct DrawOptions<'a> {
    /// Unfiltered rail counts for the quick-filter chips.
    pub counts: &'a [(&'a str, usize)],
    /// Action-availability predicate (for example `Desktop::strip_enabled`).
    /// When `Some`, contextual actions returning `false` are omitted.
    pub enabled: Option<&'a dyn Fn(&str) -> bool>,
    /// Currently hovered hit target ID, if any.
    pub hovered: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Action {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
}

#[derive(Default)]
struct Summary {
    totals: [usize; CHIPS.len()],
    selected: usize,
    resume: bool,
    stop: bool,
    remove_completed: bool,
    pop_out: bool,
    primary: Option<Action>,
}

fn needs_password(job: &Value, list: &List) -> bool {
    let id = text(job, "id");
    password(job)
        || !id.is_empty()
            && list
                .extraction
                .get(id)
                .is_some_and(|v| v == "Password needed")
}

/// Returns whether a completed download can be removed from the list via the
/// contextual strip without interrupting seeding, active extraction, or
/// password-locked archives.
pub fn is_completed_removable(job: &Value, list: &List) -> bool {
    text(job, "state") == "completed"
        && job["torrent"]["seeding"] != true
        && text(&job["archive"], "state") != "extracting"
        && !needs_password(job, list)
}

pub(crate) fn can_refresh_url(job: &Value) -> bool {
    job["torrent"].is_null()
        && job["isRemote"] != true
        && job["remoteSource"].is_null()
        && !text(job, "url")
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("remote://"))
}

fn is_permanent_failure(job: &Value) -> bool {
    matches!(
        text(&job["failure"], "kind"),
        "unsupported" | "liveStream" | "drmProtected"
    )
}

fn is_link_failure(job: &Value) -> bool {
    let kind = text(&job["failure"], "kind");
    let code = job["failure"]["httpStatus"]
        .as_u64()
        .filter(|c| (100..600).contains(c));
    let local_net = kind == "forbidden"
        && code.is_none()
        && text(&job["failure"], "message")
            .to_ascii_lowercase()
            .contains("local network");
    !local_net
        && (matches!(code, Some(401 | 403 | 404 | 410))
            || matches!(
                kind,
                "expiredUrl" | "unauthorized" | "forbidden" | "notFound"
            ))
}

pub(crate) fn needs_refresh_url(job: &Value) -> bool {
    text(job, "state") == "failed"
        && !is_permanent_failure(job)
        && can_refresh_url(job)
        && is_link_failure(job)
}

fn single_primary_action(job: &Value, list: &List) -> Option<Action> {
    if needs_password(job, list) {
        return Some(Action {
            id: "archive.passwordSelected",
            label: "Enter password",
            icon: glyph::LOCK,
        });
    }
    let state = text(job, "state");
    if state == "queued" && job["isQueued"] == true {
        return Some(Action {
            id: "inspector.queue",
            label: "Queue details",
            icon: glyph::CLOCK,
        });
    }
    if state == "failed" {
        if is_permanent_failure(job) {
            return None;
        }
        if can_refresh_url(job) && is_link_failure(job) {
            return Some(Action {
                id: "inspector.refreshUrl",
                label: "Refresh URL",
                icon: glyph::LINK,
            });
        }
        if job["isTerminal"] != true && job["canResume"] != false {
            return Some(Action {
                id: "inspector.retry",
                label: "Retry",
                icon: glyph::RELOAD,
            });
        }
        return None;
    }
    if job["canPause"] == true {
        return Some(Action {
            id: "stop",
            label: "Pause",
            icon: glyph::PAUSE,
        });
    }
    if job["canResume"] == true {
        return Some(Action {
            id: "resume",
            label: "Resume",
            icon: glyph::PLAY,
        });
    }
    if state == "completed" && job["fileRemovedAfterExtraction"] != true {
        return Some(Action {
            id: "inspector.folder",
            label: "Show folder",
            icon: glyph::FOLDER,
        });
    }
    None
}

fn summary(jobs: &[Value], list: &List) -> Summary {
    let mut result = Summary::default();
    let mut single: Option<&Value> = None;
    let mut all_completed = true;
    for job in jobs {
        let id = text(job, "id");
        for (i, (key, _)) in CHIPS.iter().enumerate() {
            if in_view(job, key) || *key == "attention" && needs_password(job, list) {
                result.totals[i] += 1;
            }
        }
        if !id.is_empty() && list.selected.contains(id) {
            result.selected += 1;
            if result.selected == 1 {
                single = Some(job);
            } else {
                single = None;
            }
            all_completed &= is_completed_removable(job, list);
            if !list.stale_remote {
                result.resume |= job["canResume"] == true;
                result.stop |= job["canPause"] == true;
            }
        }
    }
    if !list.stale_remote && result.selected > 0 {
        let all_visible_selected = result.selected == list.selected.len();
        let plain_job_selection = all_visible_selected
            && !list.has_package_selection()
            && list.provider_selected.is_empty();
        result.remove_completed = all_completed
            && plain_job_selection
            && list.focused_torrent_file().is_none()
            && result.selected <= MAX_REMOVE_SELECTION;
        if let Some(job) = single
            && plain_job_selection
        {
            result.primary = single_primary_action(job, list);
            result.pop_out = cfg!(windows);
        }
    }
    result
}

fn selection_actions(state: &Summary, enabled: Option<&dyn Fn(&str) -> bool>) -> Vec<Action> {
    let mut actions = Vec::new();
    if state.primary.is_some() || state.pop_out {
        if let Some(primary) = state.primary {
            actions.push(primary);
        }
        if state.pop_out {
            actions.push(Action {
                id: "inspector.float",
                label: "Pop out",
                icon: glyph::OPEN_WITH,
            });
        }
    } else {
        if state.resume {
            actions.push(Action {
                id: "resume",
                label: "Resume",
                icon: glyph::PLAY,
            });
        }
        if state.stop {
            actions.push(Action {
                id: "stop",
                label: "Pause",
                icon: glyph::PAUSE,
            });
        }
    }
    if state.remove_completed {
        actions.push(Action {
            id: REMOVE_COMPLETED,
            label: "",
            icon: glyph::DELETE,
        });
    }
    if let Some(check) = enabled {
        actions.retain(|action| check(action.id));
    }
    actions
}

#[derive(Clone, Copy)]
struct StripTier {
    show_counts: bool,
    tight: bool,
    show_selection: bool,
    compact_actions: bool,
}

fn chip_width(
    p: &mut Painter<'_>,
    key: &str,
    name: &str,
    count: &str,
    face: mdshared_ui::gfx::Face,
    tier: StripTier,
    room: f32,
) -> f32 {
    let pad = if tier.tight { 6. } else { 9. };
    let gap = 5.;
    let icon_w = if key == "attention" { 12. + gap } else { 0. };
    let label_w = p.measure(face, 12., name);
    let count_w = if tier.show_counts {
        gap + p.measure(Ui, 11.5, count)
    } else {
        0.
    };
    (pad * 2. + icon_w + label_w + count_w).ceil().min(room)
}

fn action_button_width(p: &mut Painter<'_>, action: Action, compact: bool, tight: bool) -> f32 {
    if compact || action.label.is_empty() {
        ICON_BTN_W
    } else {
        let pad = if tight { 7. } else { 9. };
        (pad * 2. + 13. + 6. + p.measure(Ui, 12., action.label)).ceil()
    }
}

fn right_section_width(
    p: &mut Painter<'_>,
    sel_label: Option<&str>,
    actions: &[Action],
    show_columns: bool,
    compact: bool,
    tight: bool,
) -> f32 {
    let mut w = 0.;
    if let Some(label) = sel_label {
        w += p.measure(Ui, 12., label).ceil() + 16.;
    }
    for (i, &action) in actions.iter().enumerate() {
        if i > 0 {
            w += ACTION_GAP;
        }
        w += action_button_width(p, action, compact, tight);
    }
    if !actions.is_empty() && show_columns {
        w += 9.;
    }
    if show_columns {
        w += ICON_BTN_W;
    }
    w
}

struct Palette {
    bg: mdshared_ui::gfx::Rgb,
    line: mdshared_ui::gfx::Rgb,
    ink: mdshared_ui::gfx::Rgb,
    muted: mdshared_ui::gfx::Rgb,
    hover: mdshared_ui::gfx::Rgb,
    selected_bg: mdshared_ui::gfx::Rgb,
    selected_ink: mdshared_ui::gfx::Rgb,
    selected_edge: mdshared_ui::gfx::Rgb,
    warn: mdshared_ui::gfx::Rgb,
    warn_on: mdshared_ui::gfx::Rgb,
}

fn palette(dark: bool, contrast: Option<mdshared_ui::tokens::SystemColors>) -> Palette {
    if let Some(hc) = contrast {
        return Palette {
            bg: hc.window,
            line: hc.window_text,
            ink: hc.window_text,
            muted: hc.window_text,
            hover: hc.highlight,
            selected_bg: hc.highlight,
            selected_ink: hc.highlight_text,
            selected_edge: hc.highlight,
            warn: hc.window_text,
            warn_on: hc.highlight_text,
        };
    }
    let color = |d, l| rgb(if dark { d } else { l });
    let selected_bg = color(0x2b3d51, 0xdfedfc);
    let accent = color(0x79c4ff, 0x0965b8);
    let warn = color(0xf3c475, 0x8e5600);
    Palette {
        bg: color(0x222326, 0xf7f8fa),
        line: color(0x383838, 0xdcdcdc),
        ink: color(0xe6e6e6, 0x202228),
        muted: color(0xa3a3a3, 0x545d69),
        hover: color(0x32343a, 0xe8edf3),
        selected_bg,
        selected_ink: color(0xe6e6e6, 0x202228),
        selected_edge: mix(selected_bg, accent, 0.42),
        warn,
        warn_on: warn,
    }
}

struct TierInput<'a> {
    active: &'a str,
    title_span: f32,
    counts: &'a [String; CHIPS.len()],
    sel_text: Option<&'a str>,
    actions: &'a [Action],
    show_columns: bool,
    room: f32,
}

fn pick_tiers(p: &mut Painter<'_>, input: &TierInput<'_>) -> (bool, StripTier, StripTier) {
    let single_row = [
        StripTier {
            show_counts: true,
            tight: false,
            show_selection: input.sel_text.is_some(),
            compact_actions: false,
        },
        StripTier {
            show_counts: true,
            tight: true,
            show_selection: false,
            compact_actions: false,
        },
        StripTier {
            show_counts: false,
            tight: true,
            show_selection: false,
            compact_actions: false,
        },
        StripTier {
            show_counts: false,
            tight: true,
            show_selection: false,
            compact_actions: true,
        },
    ]
    .into_iter()
    .find(|&tier| {
        let mut lw = input.title_span;
        for (i, (key, name)) in CHIPS.into_iter().enumerate() {
            if i > 0 {
                lw += CHIP_GAP;
            }
            let face = if key == input.active { Semibold } else { Ui };
            lw += chip_width(p, key, name, &input.counts[i], face, tier, input.room);
        }
        let rw = right_section_width(
            p,
            tier.show_selection.then_some(()).and(input.sel_text),
            input.actions,
            input.show_columns,
            tier.compact_actions,
            tier.tight,
        );
        lw + MIN_SECTION_GAP + rw <= input.room
    });

    if let Some(tier) = single_row {
        return (true, tier, tier);
    }

    let chip_tier = StripTier {
        show_counts: input.room >= 360.,
        tight: input.room < 460.,
        show_selection: false,
        compact_actions: false,
    };
    let right_tier = [
        StripTier {
            show_counts: chip_tier.show_counts,
            tight: false,
            show_selection: input.sel_text.is_some(),
            compact_actions: false,
        },
        StripTier {
            show_counts: chip_tier.show_counts,
            tight: true,
            show_selection: false,
            compact_actions: false,
        },
        StripTier {
            show_counts: chip_tier.show_counts,
            tight: true,
            show_selection: false,
            compact_actions: true,
        },
    ]
    .into_iter()
    .find(|tier| {
        right_section_width(
            p,
            tier.show_selection.then_some(()).and(input.sel_text),
            input.actions,
            input.show_columns,
            tier.compact_actions,
            tier.tight,
        ) <= input.room
    })
    .unwrap_or(StripTier {
        show_counts: chip_tier.show_counts,
        tight: true,
        show_selection: false,
        compact_actions: true,
    });
    (false, chip_tier, right_tier)
}

struct ChipSlot<'a> {
    key: &'static str,
    face: mdshared_ui::gfx::Face,
    name: &'static str,
    count: &'a str,
    rect: Rect,
}

struct StripChrome<'a> {
    active: &'a str,
    hovered: &'a str,
    pal: &'a Palette,
    high_contrast: bool,
    bar_bottom: f32,
}

fn draw_chips(
    p: &mut Painter<'_>,
    chips: &[ChipSlot<'_>],
    tier: StripTier,
    chrome: &StripChrome<'_>,
    hit: &mut dyn FnMut(Rect, &str),
) {
    let chip_pad = if tier.tight { 6. } else { 9. };
    let gap = 5.;
    let pal = chrome.pal;
    for slot in chips {
        let nav_id = format!("nav:{}", slot.key);
        let on = chrome.active == slot.key;
        let hot = chrome.hovered == nav_id;
        let attn = slot.key == "attention";
        let fill = if on {
            pal.selected_bg
        } else if hot {
            pal.hover
        } else {
            pal.bg
        };
        let edge = if on { pal.selected_edge } else { pal.line };
        p.frame(slot.rect, BTN_H * 0.5, fill, edge);

        let fg = if chrome.high_contrast && (on || hot) {
            pal.selected_ink
        } else if attn {
            if on { pal.warn_on } else { pal.warn }
        } else if on {
            pal.selected_ink
        } else {
            pal.muted
        };
        let count_fg = if chrome.high_contrast && (on || hot) {
            pal.selected_ink
        } else {
            pal.muted
        };

        let icon_span = if attn { 12. + gap } else { 0. };
        let label_w = p.measure(slot.face, 12., slot.name);
        let count_w = if tier.show_counts {
            gap + p.measure(Ui, 11.5, slot.count)
        } else {
            0.
        };
        let content_w = icon_span + label_w + count_w;
        let mut cx = (slot.rect.cx() - content_w * 0.5).max(slot.rect.x + chip_pad);
        let limit = (slot.rect.right() - chip_pad).max(cx);
        if attn && cx + 12. <= limit + 0.5 {
            p.icon(glyph::WARN, 12., cx + 6., slot.rect.cy(), fg);
            cx += 12. + gap;
        }
        if cx < limit {
            p.text(
                slot.face,
                12.,
                cx,
                slot.rect.cy(),
                slot.name,
                fg,
                (limit - cx).max(0.),
            );
            cx += label_w;
        }
        if tier.show_counts && cx + gap < limit {
            p.text(
                Ui,
                11.5,
                cx + gap,
                slot.rect.cy(),
                slot.count,
                count_fg,
                (limit - cx - gap).max(0.),
            );
        }
        if slot.rect.bottom() <= chrome.bar_bottom {
            hit(slot.rect, &nav_id);
        }
    }
}

struct RightStrip<'a> {
    left: f32,
    right: f32,
    y: f32,
    width: f32,
    icon_w: f32,
    sel_label: Option<&'a str>,
    actions: &'a [Action],
    show_columns: bool,
    tier: StripTier,
}

fn draw_right_strip(
    p: &mut Painter<'_>,
    strip: &RightStrip<'_>,
    chrome: &StripChrome<'_>,
    hit: &mut dyn FnMut(Rect, &str),
) {
    if strip.y + BTN_H > chrome.bar_bottom {
        return;
    }
    let pal = chrome.pal;
    let sep_y = strip.y + (BTN_H - 18.) * 0.5;
    let cols_x = strip.right - strip.icon_w;
    let actions_limit = if !strip.show_columns {
        strip.right
    } else if strip.actions.is_empty() {
        cols_x
    } else {
        cols_x - 9.
    };
    let mut rx = (strip.right - strip.width).max(strip.left);

    if let Some(label) = strip.sel_label {
        let sel_w = p.measure(Ui, 12., label).ceil();
        if rx + sel_w + 16. <= actions_limit + 0.5 {
            p.text(Ui, 12., rx, strip.y + BTN_H * 0.5, label, pal.muted, sel_w);
            rx += sel_w + 8.;
            if !strip.actions.is_empty() || strip.show_columns {
                p.fill(Rect::new(rx, sep_y, 1., 18.), pal.line);
            }
            rx += 8.;
        }
    }

    let compact = strip.tier.compact_actions || strip.icon_w < ICON_BTN_W;
    let mut drew_action = false;
    for (i, action) in strip.actions.iter().copied().enumerate() {
        if i > 0 {
            rx += ACTION_GAP;
        }
        let w = if compact || action.label.is_empty() {
            strip.icon_w
        } else {
            action_button_width(p, action, false, strip.tier.tight)
        };
        let r = Rect::new(rx, strip.y, w, BTN_H);
        rx += w;
        if r.right() > actions_limit + 0.5 || r.x < strip.left - 0.5 {
            continue;
        }
        let hot = chrome.hovered == action.id;
        let fg = if hot && chrome.high_contrast {
            pal.selected_ink
        } else {
            pal.ink
        };
        if hot {
            p.frame(r, 5., pal.hover, pal.hover);
        }
        if compact || action.label.is_empty() {
            p.icon(action.icon, 13., r.cx(), r.cy(), fg);
        } else {
            let text_w = p.measure(Ui, 12., action.label);
            let start = r.cx() - (13. + 6. + text_w) * 0.5;
            p.icon(action.icon, 13., start + 6.5, r.cy(), fg);
            p.text(
                Ui,
                12.,
                start + 19.,
                r.cy(),
                action.label,
                fg,
                (r.right() - start - 19.).max(0.),
            );
        }
        hit(r, action.id);
        drew_action = true;
    }

    if strip.show_columns {
        if drew_action && cols_x - 5. >= strip.left {
            p.fill(Rect::new(cols_x - 5., sep_y, 1., 18.), pal.line);
        }
        let cols = Rect::new(cols_x, strip.y, strip.icon_w, BTN_H);
        if cols.x >= strip.left - 0.5 && cols.right() <= strip.right + 0.5 {
            let hot = chrome.hovered == "columns";
            let fg = if hot && chrome.high_contrast {
                pal.selected_ink
            } else {
                pal.ink
            };
            if hot {
                p.frame(cols, 5., pal.hover, pal.hover);
            }
            p.icon(COLUMNS_ICON, 13., cols.cx(), cols.cy(), fg);
            hit(cols, "columns");
        }
    }
}

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    active: &str,
    jobs: &[Value],
    list: &List,
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) -> Rect {
    draw_with_options(
        p,
        bounds,
        active,
        jobs,
        list,
        dark,
        &DrawOptions::default(),
        hit,
    )
}

/// Supply the rail's unfiltered counts when available.
/// Command eligibility always uses the visible selection.
#[allow(clippy::too_many_arguments)]
pub fn draw_with_counts(
    p: &mut Painter<'_>,
    bounds: Rect,
    active: &str,
    jobs: &[Value],
    list: &List,
    dark: bool,
    counts: &[(&str, usize)],
    hit: &mut dyn FnMut(Rect, &str),
) -> Rect {
    draw_with_options(
        p,
        bounds,
        active,
        jobs,
        list,
        dark,
        &DrawOptions {
            counts,
            ..Default::default()
        },
        hit,
    )
}

/// Full entry point allowing the desktop shell to supply unfiltered counts,
/// an action-enable predicate (`Desktop::strip_enabled`), and hover state.
#[allow(clippy::too_many_arguments)]
pub fn draw_with_options(
    p: &mut Painter<'_>,
    bounds: Rect,
    active: &str,
    jobs: &[Value],
    list: &List,
    dark: bool,
    options: &DrawOptions<'_>,
    hit: &mut dyn FnMut(Rect, &str),
) -> Rect {
    if bounds.w < 50. || bounds.h < 36. {
        return bounds;
    }
    let mut state = summary(jobs, list);
    for (i, (key, _)) in CHIPS.into_iter().enumerate() {
        if let Some((_, n)) = options.counts.iter().find(|(k, _)| *k == key) {
            state.totals[i] = *n;
        }
    }
    let actions = selection_actions(&state, options.enabled);
    let show_columns = options.enabled.is_none_or(|check| check("columns"));
    let sel_text = (state.selected > 0).then(|| format!("{} selected", state.selected));
    let pal = palette(dark, list.contrast);
    let left = bounds.x + PAD_X;
    let right = bounds.right() - PAD_X;
    let room = (bounds.w - PAD_X * 2.).max(0.);
    let heading = title(active);
    let show_title = !CHIPS.iter().any(|(key, _)| *key == active) && !active.starts_with("queue:");
    let title_w = if show_title {
        (p.measure(Semibold, 13., &heading) + 1.).min(room)
    } else {
        0.
    };
    let title_span = if show_title { title_w + 12. } else { 0. };
    let count_strings: [String; CHIPS.len()] = std::array::from_fn(|i| state.totals[i].to_string());

    let (single_row, chip_tier, right_tier) = pick_tiers(
        p,
        &TierInput {
            active,
            title_span,
            counts: &count_strings,
            sel_text: sel_text.as_deref(),
            actions: &actions,
            show_columns,
            room,
        },
    );

    let y0 = bounds.y + 6.;
    let mut x = left + title_span;
    let mut y = y0;
    let mut chips = Vec::with_capacity(CHIPS.len());
    for (i, (key, name)) in CHIPS.into_iter().enumerate() {
        let face = if key == active { Semibold } else { Ui };
        let width = chip_width(p, key, name, &count_strings[i], face, chip_tier, room);
        if x > left && x + width > right + 0.5 {
            x = left;
            y += ROW_STEP;
        }
        chips.push(ChipSlot {
            key,
            face,
            name,
            count: &count_strings[i],
            rect: Rect::new(x, y, width, BTN_H),
        });
        x += width + CHIP_GAP;
    }

    let shown_sel = right_tier
        .show_selection
        .then_some(())
        .and(sel_text.as_deref());
    let mut right_w = right_section_width(
        p,
        shown_sel,
        &actions,
        show_columns,
        right_tier.compact_actions,
        right_tier.tight,
    );
    let mut icon_w = ICON_BTN_W;
    if right_w > room {
        let count = actions.len() + usize::from(show_columns);
        if count > 0 {
            let sep_w = if !actions.is_empty() && show_columns {
                9.
            } else {
                0.
            };
            let gaps = actions.len().saturating_sub(1) as f32 * ACTION_GAP;
            icon_w = ((room - sep_w - gaps) / count as f32).clamp(18., ICON_BTN_W);
            right_w = icon_w * count as f32 + sep_w + gaps;
        }
    }

    let right_y = if single_row {
        y0
    } else if x - CHIP_GAP + MIN_SECTION_GAP + right_w <= right + 0.5 {
        y
    } else {
        y + ROW_STEP
    };

    let height = (right_y - bounds.y + BTN_H + 7.).max(STRIP_H).min(bounds.h);
    let bar = Rect {
        h: height,
        ..bounds
    };
    let clip = p.clip(bar);
    p.fill(bar, pal.bg);
    p.fill(Rect::new(bar.x, bar.bottom() - 1., bar.w, 1.), pal.line);

    if show_title {
        crate::shell::heading(p, Rect::new(left, y0, title_w, BTN_H), &heading, pal.ink);
    }
    let chrome = StripChrome {
        active,
        hovered: options.hovered,
        pal: &pal,
        high_contrast: list.contrast.is_some(),
        bar_bottom: bar.bottom(),
    };
    draw_chips(p, &chips, chip_tier, &chrome, hit);
    draw_right_strip(
        p,
        &RightStrip {
            left,
            right,
            y: right_y,
            width: right_w,
            icon_w,
            sel_label: shown_sel,
            actions: &actions,
            show_columns,
            tier: right_tier,
        },
        &chrome,
        hit,
    );

    p.restore(clip);
    Rect::new(bounds.x, bar.bottom(), bounds.w, bounds.h - height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::Gfx;
    use serde_json::json;

    fn render_strip(
        width: f32,
        height: f32,
        active: &str,
        jobs: &[Value],
        list: &List,
        dark: bool,
    ) -> (Bitmap, Rect, Vec<(Rect, String)>) {
        render_strip_with(
            width,
            height,
            active,
            jobs,
            list,
            dark,
            &DrawOptions::default(),
        )
    }

    fn render_strip_with(
        width: f32,
        height: f32,
        active: &str,
        jobs: &[Value],
        list: &List,
        dark: bool,
        options: &DrawOptions<'_>,
    ) -> (Bitmap, Rect, Vec<(Rect, String)>) {
        let mut bitmap = Bitmap::new(width.ceil() as u32, height.ceil() as u32);
        let mut gfx = Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut hits = Vec::new();
        let rest = draw_with_options(
            &mut p,
            Rect::new(0., 0., width, height),
            active,
            jobs,
            list,
            dark,
            options,
            &mut |r, id| hits.push((r, id.to_owned())),
        );
        (bitmap, rest, hits)
    }

    fn assert_non_overlapping(bar: Rect, hits: &[(Rect, String)], label: &str) {
        for (r, id) in hits {
            assert!(
                r.w > 0. && r.h > 0.,
                "{label}: degenerate hit rect for {id}: {r:?}"
            );
            assert!(
                r.x >= bar.x - 0.5
                    && r.right() <= bar.right() + 0.5
                    && r.y >= bar.y - 0.5
                    && r.bottom() <= bar.bottom() + 0.5,
                "{label}: {id} ({r:?}) escapes bar ({bar:?})"
            );
        }
        for i in 0..hits.len() {
            for j in (i + 1)..hits.len() {
                let (a, id_a) = &hits[i];
                let (b, id_b) = &hits[j];
                let overlap = a.x < b.right() - 0.5
                    && b.x < a.right() - 0.5
                    && a.y < b.bottom() - 0.5
                    && b.y < a.bottom() - 0.5;
                assert!(!overlap, "{label}: {id_a} ({a:?}) overlaps {id_b} ({b:?})");
            }
        }
    }

    fn has_pixel(bitmap: &Bitmap, area: Rect, pred: impl Fn(u8, u8, u8) -> bool) -> bool {
        let x0 = area.x.max(0.).floor() as usize;
        let y0 = area.y.max(0.).floor() as usize;
        let x1 = area.right().min(bitmap.width as f32).ceil() as usize;
        let y1 = area.bottom().min(bitmap.height as f32).ceil() as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * bitmap.width as usize + x) * 4;
                if pred(bitmap.pixels[i + 2], bitmap.pixels[i + 1], bitmap.pixels[i]) {
                    return true;
                }
            }
        }
        false
    }

    fn slice_pixels(bitmap: &Bitmap, area: Rect) -> Vec<u8> {
        let x0 = area.x.max(0.).floor() as usize;
        let y0 = area.y.max(0.).floor() as usize;
        let x1 = area.right().min(bitmap.width as f32).ceil() as usize;
        let y1 = area.bottom().min(bitmap.height as f32).ceil() as usize;
        let mut out = Vec::new();
        for y in y0..y1 {
            let start = (y * bitmap.width as usize + x0) * 4;
            let end = (y * bitmap.width as usize + x1) * 4;
            out.extend_from_slice(&bitmap.pixels[start..end]);
        }
        out
    }

    #[test]
    fn rail_counts_match_filters_for_mixed_active_and_standalone_rows() {
        let jobs = [
            json!({"state":"downloading","fileName":"a.ZIP"}),
            json!({"state":"completed","torrent":{"seeding":true},"categoryName":"Video"}),
            json!({"state":"failed","needsPassword":true,"archive":{"state":"failed"}}),
            json!({"firstVolume":"sample.zip","jobIds":["a"]}),
        ];
        let provider = [json!({"provider":"TorBox","state":"waiting"})];
        let keys = [
            "all",
            "waitTB",
            "unf:active",
            "tor:seeding",
            "tor:active",
            "extractions",
            "attention",
            "cat:Video",
            "cat:compressed",
        ];
        for (key, n) in rail_counts(&jobs, &provider, &Value::Null, keys.into_iter(), 2) {
            let src: &[Value] = if key == "waitTB" { &provider } else { &jobs };
            assert_eq!(
                n,
                src.iter().filter(|j| matches(j, key, "")).count()
                    + if matches!(key, "all" | "extractions") {
                        2
                    } else {
                        0
                    },
                "{key}"
            );
        }
    }

    #[test]
    fn search_intersects_view_and_uses_display_details() {
        let j = json!({"state":"retryWaiting","fileName":"Résumé.zip","url":"https://host/a",
            "failure":{"message":"Disk full"},"archiveText":"Password needed"});
        for q in [" résumé ", "HOST", "disk full", "PASSWORD"] {
            assert!(matches(&j, "unf:active", q));
            assert!(!matches(&j, "unf:failed", q));
        }
        assert!(matches(&j, "pwd", ""));
        assert!(matches(&json!({"state":"paused"}), "unf:queued", ""));
        assert!(!matches(&json!({"state":"cancelled"}), "unf", ""));
    }

    #[test]
    fn explicit_category_beats_extension_and_rail_label_maps_to_id() {
        let settings = json!({"customCategories":[{"name":"Datasets","id":"user-12"}]});
        let j = json!({"categoryId":"user-12","fileName":"test.csv"});
        assert_eq!(categories(&settings).last().unwrap(), "Datasets");
        assert!(matches(&j, &resolve_key(&settings, "cat:Datasets"), ""));
        assert!(!matches(&j, "cat:Documents", ""));
        assert!(matches(
            &json!({"fileName":"test.CSV"}),
            "cat:Documents",
            ""
        ));
    }

    #[test]
    fn torrent_subviews_overlap_but_groups_are_exclusive() {
        let seed = json!({"state":"completed","torrent":{"seeding":true}});
        assert!(matches(&seed, "completed", "") && matches(&seed, "tor:seeding", ""));
        assert!(!matches(&seed, "tor:stopped", ""));
        let mut j =
            json!({"state":"connecting","torrent":{},"startedAt":"1970-01-01T02:00:01.5+02:00"});
        assert_eq!(started_at(text(&j, "startedAt")), Some(1.5));
        assert!(matches(&j, "tor:stalled", ""));
        j["torrent"]["checking"] = json!(true);
        assert!(matches(&j, "tor:checking", "") && matches(&j, "tor:downloading", ""));
        assert!(!matches(&j, "tor:stalled", ""));
        j["torrent"]["checking"] = json!(false);
        j["startedAt"] = json!("9999-01-01T00:00:00Z");
        assert!(!matches(&j, "tor:stalled", ""));
    }

    #[test]
    fn waiting_is_distinct_from_provider_backed_download() {
        assert!(!matches(
            &json!({"provider":"TorBox","state":"waiting"}),
            "fromTB",
            ""
        ));
        assert!(matches(
            &json!({"isRemote":true,"remoteProvider":"TorBox"}),
            "fromTB",
            ""
        ));
        assert!(matches(
            &json!({"provider":"TorBox","state":"waiting"}),
            "waitTB",
            ""
        ));
        assert!(!matches(
            &json!({"isRemote":true,"remoteProvider":"torbox"}),
            "waitTB",
            ""
        ));
    }

    #[test]
    fn attention_is_a_union_and_does_not_count_one_job_twice() {
        let rows = [
            json!({"state":"completed","archive":{"failureKind":"wrongPassword"}}),
            json!({"state":"failed","needsPassword":true}),
            json!({"state":"completed","archive":{"state":"failed"}}),
            json!({"state":"queued"}),
        ];
        assert_eq!(summary(&rows, &List::default()).totals, [4, 0, 1, 3]);
        assert!(matches(&rows[0], "pwd", ""));
    }

    #[test]
    fn eligibility_is_union_of_visible_selected_host_flags() {
        let jobs = [
            json!({"id":"a","state":"paused","canResume":true}),
            json!({"id":"b","state":"downloading","canPause":true}),
            json!({"id":"c","state":"failed","torrent":{},"needsPassword":true}),
        ];
        let mut list = List::default();
        list.select_all(&jobs);
        let all = summary(&jobs, &list);
        assert_eq!(all.totals, [3, 1, 1, 1]);
        assert_eq!(all.selected, 3);
        assert!(all.resume && all.stop && !all.remove_completed && !all.pop_out);
        let visible = summary(&jobs[1..], &list);
        assert_eq!(visible.selected, 2);
        assert!(!visible.resume && visible.stop && !visible.remove_completed);
        list.stale_remote = true;
        let offline = summary(&jobs, &list);
        assert_eq!(offline.totals, all.totals);
        assert!(!offline.resume && !offline.stop && !offline.remove_completed && !offline.pop_out);
        list.stale_remote = false;
        list.clear();
        let none = summary(&jobs, &list);
        assert_eq!(none.selected, 0);
        assert!(!none.resume && !none.stop && !none.remove_completed);
    }

    #[test]
    fn empty_selection_hides_selection_actions_and_keeps_columns() {
        let jobs = [
            json!({"id":"a","state":"downloading","canPause":true}),
            json!({"id":"b","state":"completed"}),
        ];
        let list = List::default();
        let (_, rest, hits) = render_strip(1000., 120., "all", &jobs, &list, true);
        assert_eq!(rest.y, STRIP_H);
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "nav:all",
                "nav:unf:active",
                "nav:unf:queued",
                "nav:attention",
                "columns"
            ]
        );
    }

    #[test]
    fn single_selection_contextual_actions_and_completed_only_remove() {
        let cases: &[(&str, Value, Option<&str>, bool)] = &[
            (
                "downloading",
                json!({"id":"1","state":"downloading","canPause":true}),
                Some("stop"),
                false,
            ),
            (
                "paused",
                json!({"id":"1","state":"paused","canResume":true}),
                Some("resume"),
                false,
            ),
            (
                "queued_in_queue",
                json!({"id":"1","state":"queued","isQueued":true,"queueId":1}),
                Some("inspector.queue"),
                false,
            ),
            (
                "password",
                json!({"id":"1","state":"completed","needsPassword":true}),
                Some("archive.passwordSelected"),
                false,
            ),
            (
                "expired_link",
                json!({"id":"1","state":"failed","url":"https://example.test/a.zip",
                    "failure":{"kind":"expiredUrl","httpStatus":403}}),
                Some("inspector.refreshUrl"),
                false,
            ),
            (
                "failed_retry",
                json!({"id":"1","state":"failed","failure":{"kind":"network"}}),
                Some("inspector.retry"),
                false,
            ),
            (
                "completed",
                json!({"id":"1","state":"completed"}),
                Some("inspector.folder"),
                true,
            ),
            (
                "completed_removed_after_extract",
                json!({"id":"1","state":"completed","fileRemovedAfterExtraction":true}),
                None,
                true,
            ),
            (
                "seeding_torrent",
                json!({"id":"1","state":"completed","canPause":true,"torrent":{"seeding":true}}),
                Some("stop"),
                false,
            ),
            (
                "extracting_completed",
                json!({"id":"1","state":"completed","archive":{"state":"extracting"}}),
                Some("inspector.folder"),
                false,
            ),
        ];

        for (label, job, primary, expect_remove) in cases {
            let jobs = [job.clone()];
            let mut list = List::default();
            list.selected.insert("1".into());
            let (_, _, hits) = render_strip(1000., 120., "all", &jobs, &list, true);
            let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
            let mut expected = vec![
                "nav:all",
                "nav:unf:active",
                "nav:unf:queued",
                "nav:attention",
            ];
            if let Some(id) = primary {
                expected.push(id);
            }
            if cfg!(windows) {
                expected.push("inspector.float");
            }
            if *expect_remove {
                expected.push(REMOVE_COMPLETED);
            }
            expected.push("columns");
            assert_eq!(ids, expected, "case {label}");
            assert!(!ids.contains(&"delete"), "static delete leaked in {label}");
        }
    }

    #[test]
    fn multi_package_selection_is_never_plain_completed_rows() {
        let jobs = ["a", "b", "c", "d"].map(|id| json!({"id":id,"state":"completed"}));
        let mut list = List::default();
        list.groups = vec![
            json!({"id":"p","jobIds":["a","b"]}),
            json!({"id":"q","jobIds":["c","d"]}),
        ];
        list.select_all(&jobs);
        assert!(list.package.is_none() && list.has_package_selection());
        assert!(!summary(&jobs, &list).remove_completed);
    }

    #[test]
    fn multi_selection_preserves_bulk_actions_and_guards_completed_remove() {
        let jobs = [
            json!({"id":"a","state":"completed"}),
            json!({"id":"b","state":"completed"}),
            json!({"id":"c","state":"paused","canResume":true}),
            json!({"id":"d","state":"downloading","canPause":true}),
        ];

        // All selected completed -> Remove from list allowed, no Pop out.
        let mut list = List::default();
        list.selected.insert("a".into());
        list.selected.insert("b".into());
        let (_, _, hits) = render_strip(1000., 120., "all", &jobs, &list, true);
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert!(ids.contains(&REMOVE_COMPLETED));
        assert!(!ids.contains(&"inspector.float"));
        assert!(!ids.contains(&"resume") && !ids.contains(&"stop"));
        assert!(ids.contains(&"columns"));

        // Mixed completed + paused + downloading -> bulk Resume & Pause, NO Remove.
        list.selected.insert("c".into());
        list.selected.insert("d".into());
        let (_, _, hits) = render_strip(1000., 120., "all", &jobs, &list, true);
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert!(ids.contains(&"resume") && ids.contains(&"stop"));
        assert!(!ids.contains(&REMOVE_COMPLETED));
        assert!(!ids.contains(&"inspector.float"));

        // Hidden non-completed item in list.selected while only completed visible -> NO Remove, NO Pop out.
        list.clear();
        list.selected.insert("a".into());
        list.selected.insert("c".into());
        let (_, _, hits) = render_strip(1000., 120., "completed", &jobs[..1], &list, true);
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert!(!ids.contains(&REMOVE_COMPLETED));
        assert!(!ids.contains(&"inspector.float"));

        // Package selection suppresses Pop out and Remove even with 1 completed member.
        list.clear();
        list.selected.insert("a".into());
        list.package = Some("pkg-1".into());
        let (_, _, hits) = render_strip(1000., 120., "all", &jobs, &list, true);
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert!(!ids.contains(&REMOVE_COMPLETED));
        assert!(!ids.contains(&"inspector.float"));

        // Provider selection suppresses Remove and Pop out.
        list.clear();
        list.selected.insert("a".into());
        list.provider_selected.insert("tb-1".into());
        let (_, _, hits) = render_strip(1000., 120., "all", &jobs, &list, true);
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert!(!ids.contains(&REMOVE_COMPLETED));
        assert!(!ids.contains(&"inspector.float"));
    }

    #[test]
    fn draw_with_options_respects_enabled_predicate_and_hover() {
        let jobs = [json!({"id":"a","state":"completed"})];
        let mut list = List::default();
        list.selected.insert("a".into());

        let enabled = |id: &str| !matches!(id, "inspector.folder" | REMOVE_COMPLETED);
        let (bmp_plain, rest, hits) = render_strip_with(
            1000.,
            120.,
            "all",
            &jobs,
            &list,
            true,
            &DrawOptions {
                counts: &[("all", 9)],
                enabled: Some(&enabled),
                hovered: "",
            },
        );
        let ids: Vec<_> = hits.iter().map(|(_, id)| id.as_str()).collect();
        assert!(!ids.contains(&"inspector.folder"));
        assert!(!ids.contains(&REMOVE_COMPLETED));
        assert!(ids.contains(&"columns"));

        let (bmp_hover, _, _) = render_strip_with(
            1000.,
            120.,
            "all",
            &jobs,
            &list,
            true,
            &DrawOptions {
                counts: &[("all", 9)],
                enabled: Some(&enabled),
                hovered: "columns",
            },
        );
        let cols = hits
            .iter()
            .find(|(_, id)| id == "columns")
            .map(|(r, _)| *r)
            .unwrap();
        assert_ne!(
            slice_pixels(&bmp_plain, cols),
            slice_pixels(&bmp_hover, cols),
            "hovering columns should visibly highlight the button"
        );
        assert_non_overlapping(Rect::new(0., 0., 1000., rest.y), &hits, "enabled-options");
    }

    #[test]
    fn strip_paints_needs_attention_icon_selection_count_and_no_static_red() {
        let jobs = [
            json!({"id":"a","state":"completed"}),
            json!({"id":"b","state":"completed"}),
            json!({"id":"c","state":"failed","failure":{"kind":"network"}}),
        ];
        let mut one = List::default();
        one.selected.insert("a".into());
        let mut two = List::default();
        two.selected.insert("a".into());
        two.selected.insert("b".into());

        for dark in [true, false] {
            let (bmp1, rest, hits) = render_strip(1000., 120., "all", &jobs, &one, dark);
            let bar = Rect::new(0., 0., 1000., rest.y);
            // No static red (#c42b1c) Delete button anywhere in the strip.
            assert!(
                !has_pixel(&bmp1, bar, |r, g, b| r > 170 && g < 75 && b < 60),
                "unexpected red button in dark={dark}"
            );
            // Needs attention chip paints the amber warning icon on its left side.
            let attn = hits
                .iter()
                .find(|(_, id)| id == "nav:attention")
                .map(|(r, _)| *r)
                .unwrap();
            let icon_box = Rect::new(attn.x + 4., attn.y + 4., 22., attn.h - 8.);
            assert!(
                has_pixel(&bmp1, icon_box, |r, g, b| {
                    if dark {
                        r > 180 && g > 140 && b < 150
                    } else {
                        r > 110 && g > 60 && b < 60
                    }
                }),
                "missing amber warning icon in Needs attention chip (dark={dark})"
            );
            // Selection counter paints to the left of the first action button and updates for N selected.
            let first_action = hits
                .iter()
                .find(|(_, id)| id == "inspector.folder")
                .map(|(r, _)| *r)
                .unwrap();
            let count_zone = Rect::new(
                (first_action.x - 95.).max(attn.right() + 4.),
                bar.y + 4.,
                90.,
                bar.h - 8.,
            );
            let bg = if dark {
                [0x22, 0x23, 0x26]
            } else {
                [0xf7, 0xf8, 0xfa]
            };
            assert!(
                has_pixel(&bmp1, count_zone, |r, g, b| [r, g, b] != bg),
                "missing '1 selected' label in dark={dark}"
            );
            let (bmp2, _, hits2) = render_strip(1000., 120., "all", &jobs, &two, dark);
            let remove2 = hits2
                .iter()
                .find(|(_, id)| id == REMOVE_COMPLETED)
                .map(|(r, _)| *r)
                .unwrap();
            let count_zone2 = Rect::new(
                (remove2.x - 95.).max(attn.right() + 4.),
                bar.y + 4.,
                90.,
                bar.h - 8.,
            );
            assert!(
                has_pixel(&bmp2, count_zone2, |r, g, b| [r, g, b] != bg),
                "missing '2 selected' label in dark={dark}"
            );
            assert_ne!(
                slice_pixels(&bmp1, bar),
                slice_pixels(&bmp2, bar),
                "strip did not update between 1 selected and 2 selected"
            );
        }
    }

    #[test]
    fn strip_layout_stays_valid_and_non_overlapping_across_widths() {
        let jobs = [
            json!({"id":"a","state":"completed"}),
            json!({"id":"b","state":"downloading","canPause":true}),
            json!({"id":"c","state":"queued","isQueued":true,"queueId":1}),
            json!({"id":"d","state":"failed","needsPassword":true}),
        ];
        let mut one = List::default();
        one.selected.insert("a".into());
        let mut many = List::default();
        many.select_all(&jobs);
        let empty = List::default();

        for dark in [true, false] {
            for (state_name, list) in [("empty", &empty), ("one", &one), ("many", &many)] {
                for active in ["all", "tor:downloading"] {
                    for width in [1200., 1020., 780., 668., 558., 518., 440., 320., 220., 80.] {
                        let (_, rest, hits) = render_strip(width, 200., active, &jobs, list, dark);
                        let bar = Rect::new(0., 0., width, rest.y);
                        assert_non_overlapping(
                            bar,
                            &hits,
                            &format!("{dark}/{state_name}/{active}/{width}"),
                        );
                        assert!(
                            hits.iter().any(|(_, id)| id == "columns"),
                            "missing columns at {dark}/{state_name}/{active}/{width}"
                        );
                        if active == "all" && width >= 780. {
                            assert_eq!(
                                bar.h, STRIP_H,
                                "expected single 40px row at {dark}/{state_name}/{active}/{width}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn high_contrast_strip_renders_cleanly() {
        let jobs = [json!({"id":"a","state":"completed"})];
        let mut list = List::default();
        list.selected.insert("a".into());
        list.contrast = Some(mdshared_ui::tokens::SystemColors {
            window: [0, 0, 0],
            window_text: [255, 255, 255],
            highlight: [0, 120, 215],
            highlight_text: [255, 255, 255],
            gray_text: [160, 160, 160],
            button_face: [0, 0, 0],
            button_text: [255, 255, 255],
            hot_light: [255, 255, 0],
        });
        let (_, rest, hits) = render_strip(900., 120., "attention", &jobs, &list, true);
        assert_non_overlapping(Rect::new(0., 0., 900., rest.y), &hits, "high-contrast");
        assert!(hits.iter().any(|(_, id)| id == REMOVE_COMPLETED));
        assert!(hits.iter().any(|(_, id)| id == "columns"));
    }
}
