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
            id.eq_ignore_ascii_case(&active[4..]) || job["categoryName"] == &active[4..]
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

#[derive(Default)]
struct Summary {
    totals: [usize; CHIPS.len()],
    resume: bool,
    stop: bool,
    delete: bool,
}

fn summary(jobs: &[Value], list: &List) -> Summary {
    let mut result = Summary::default();
    for job in jobs {
        let id = text(job, "id");
        for (i, (key, _)) in CHIPS.iter().enumerate() {
            if in_view(job, key)
                || *key == "attention"
                    && list
                        .extraction
                        .get(id)
                        .is_some_and(|v| v == "Password needed")
            {
                result.totals[i] += 1;
            }
        }
        if !list.stale_remote && !id.is_empty() && list.selected.contains(id) {
            result.resume |= job["canResume"] == true;
            result.stop |= job["canPause"] == true;
            result.delete |= job["state"] != "extracting";
        }
    }
    result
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
    draw_with_counts(p, bounds, active, jobs, list, dark, &[], hit)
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
    if bounds.w < 50. || bounds.h < 36. {
        return bounds;
    }
    let mut state = summary(jobs, list);
    let color = |d, l| rgb(if dark { d } else { l });
    let bg = color(0x262626, 0xf7f8fa);
    let line = color(0x383838, 0xdcdcdc);
    let ink = color(0xe6e6e6, 0x202228);
    let muted = color(0xa3a3a3, 0x545d69);
    let card = color(0x292929, 0xffffff);
    let left = bounds.x + 10.;
    let right = bounds.right() - 10.;
    let room = bounds.w - 20.;
    let heading = title(active);
    let heading_min = match active {
        "all" => 87.765625,
        "tor" => 50.328125,
        "extractions" => 67.859375,
        "waitTB" => 116.125,
        _ => 0.,
    };
    let show_title = !CHIPS.iter().any(|(key, _)| *key == active) && !active.starts_with("queue:");
    let title_w = if show_title {
        (p.measure(Semibold, 13., &heading) + 1.)
            .max(heading_min)
            .min(room)
    } else {
        0.
    };
    let mut x = left + if show_title { title_w + 12. } else { 0. };
    let mut y = bounds.y + 4.;
    let mut chips = Vec::new();
    for (i, (key, name)) in CHIPS.into_iter().enumerate() {
        if let Some((_, n)) = counts.iter().find(|(k, _)| *k == key) {
            state.totals[i] = *n;
        }
        let label = format!("{name} ({})", state.totals[i]);
        let face = if key == active { Semibold } else { Ui };
        // Browser buttons use a different font from the native UI. Preserve
        // their one-digit outer widths and grow with the live count.
        let (normal, selected) = match key {
            "all" => (53.34375, 55.34375),
            "unf:active" => (72.6875, 76.015625),
            "unf:queued" => (83., 83.),
            "attention" => (130., 130.),
            _ => unreachable!(),
        };
        let base = if key == active { selected } else { normal };
        let extra_digits = state.totals[i].checked_ilog10().unwrap_or(0);
        let width = (p.measure(face, 12., &label) + 17.)
            .max(base + extra_digits as f32 * 6.671875)
            .min(room);
        if x + width > right {
            x = left;
            y += 31.;
        }
        chips.push((key, face, label, Rect::new(x, y, width, 25.)));
        x += width + 6.;
    }
    // main-http.json: 1px divider, 10px inset, three 5px gaps.
    let compact = room < 262.14;
    let widths = if compact {
        [((room - 26.) / 4.).clamp(18., 30.); 4]
    } else {
        [78.36, 60.03, 67.75, 30.]
    };
    let action_w = widths.iter().sum::<f32>() + 26.;
    if x + action_w > right {
        y += 31.;
    }
    let height = (y - bounds.y + 31.).max(36.).min(bounds.h);
    let bar = Rect {
        h: height,
        ..bounds
    };
    let clip = p.clip(bar);
    p.fill(bar, bg);
    p.fill(Rect::new(bar.x, bar.bottom() - 1., bar.w, 1.), line);
    let shift = if height == 36. { 1. } else { 0. };
    crate::shell::heading(
        p,
        Rect::new(left, bar.y + 6.5 + shift, title_w, 20.),
        &heading,
        ink,
    );
    for (key, face, label, mut r) in chips {
        r.y += shift;
        let on = active == key;
        let tone = match key {
            "attention" => Some(color(0xf3c475, 0x8e5600)),
            _ => None,
        };
        let edge = tone.unwrap_or(if on { color(0x4aa3f0, 0x1f6fc5) } else { line });
        p.frame(
            r,
            12.5,
            if on { color(0x2b3d51, 0xdfedfc) } else { bg },
            edge,
        );
        p.text_center(
            face,
            12.,
            r,
            &label,
            tone.unwrap_or(if on { ink } else { muted }),
        );
        if r.bottom() <= bar.bottom() {
            hit(r, &format!("nav:{key}"));
        }
    }
    let mut x = right - action_w;
    let y = y + shift * 0.5;
    p.fill(Rect::new(x, y, 1., 26.), line);
    x += 11.;
    let actions = [
        ("resume", "Resume", glyph::PLAY, state.resume),
        ("stop", "Pause", glyph::PAUSE, state.stop),
        ("delete", "Delete", glyph::DELETE, state.delete),
        ("columns", "", "M2 2h12v12H2zM6 2v12M10 2v12", true),
    ];
    for ((id, label, icon, enabled), w) in actions.into_iter().zip(widths) {
        let r = Rect::new(x, y, w, 26.);
        x += w + 5.;
        if r.x < left || r.bottom() > bar.bottom() {
            continue;
        }
        let fade = |c| if enabled { c } else { mix(bg, c, 0.42) };
        let danger = id == "delete";
        if danger {
            p.rbox(r, 6., fade(rgb(0xc42b1c)));
        } else if id != "columns" {
            p.frame(r, 6., fade(card), fade(line));
        }
        let fg = fade(if danger { rgb(0xffffff) } else { ink });
        if compact || label.is_empty() {
            p.icon(icon, 13., r.cx(), r.cy(), fg);
        } else {
            let face = if danger { Semibold } else { Ui };
            let start = r.cx() - (p.measure(face, 12., label) + 16.) / 2.;
            p.icon(icon, 12., start + 6., r.cy(), fg);
            p.text(
                face,
                12.,
                start + 16.,
                r.cy(),
                label,
                fg,
                r.right() - start - 16.,
            );
        }
        if enabled {
            hit(r, id);
        }
    }
    p.restore(clip);
    Rect::new(bounds.x, bar.bottom(), bounds.w, bounds.h - height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        assert!(all.resume && all.stop && all.delete);
        let visible = summary(&jobs[1..], &list);
        assert!(!visible.resume && visible.stop);
        list.stale_remote = true;
        let offline = summary(&jobs, &list);
        assert_eq!(offline.totals, all.totals);
        assert!(!offline.resume && !offline.stop && !offline.delete);
        list.stale_remote = false;
        list.clear();
        assert!(!summary(&jobs, &list).delete);
    }
}
