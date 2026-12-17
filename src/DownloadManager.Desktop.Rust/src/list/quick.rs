//! Inline local job row quick actions (on hover/selection) and clickable queued status.
use super::{Column, Job, List, ROW_TEXT_FACE, ROW_TEXT_SIZE, button_hit, text};
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb, rgb};
use mdshared_ui::tokens::SystemColors;
use serde_json::Value;

pub(super) const BTN_W: f32 = 26.;
pub(super) const BTN_H: f32 = 24.;
pub(super) const BTN_GAP: f32 = 3.;
pub(super) const RIGHT_INSET: f32 = 6.;
pub(super) const CLEARANCE: f32 = 4.;
pub(super) const TEXT_GAP: f32 = 6.;
pub(super) const MIN_TEXT_W: f32 = 6.;

const QUEUED_H: f32 = 22.;
const QUEUED_H_BAR: f32 = 18.;
const QUEUED_ICON: f32 = 12.;
const QUEUED_CHEVRON: f32 = 10.;
const QUEUED_ICON_GAP: f32 = 5.;
const QUEUED_CHEVRON_GAP: f32 = 4.;
const QUEUED_PAD_X: f32 = 4.;

// 16x16 DIP stroke paths matching usability-preview.html and the toolkit grid.
const ICON_PAUSE: &str = "M5.5 3.5V12.5M10.5 3.5V12.5";
const ICON_RESUME: &str = "M5 3L13 8L5 13Z";
const ICON_QUEUE: &str = "M13.5 8a5.5 5.5 0 1 1-11 0a5.5 5.5 0 1 1 11 0M8 4.5V8L10.5 9.5";
const ICON_FOLDER: &str = "M2 3.5H6.5L8 5.5H14V13H2ZM2 6.5H14";
const ICON_PASSWORD: &str = "M3 7H13V14H3ZM5 7V5A3 3 0 0 1 11 5V7M8 10V11";
const ICON_REFRESH_URL: &str = "M13 7A5 5 0 1 0 13 10M13 3V7H9";
const ICON_FLOAT: &str = "M9 2.5H13.5V7M13.5 2.5L7 9M7 3.5H2.5V13.5H12.5V9";
const ICON_CHEVRON_RIGHT: &str = "M6 4L10 8L6 12";

fn needs_password(job: &Value) -> bool {
    if text(job, "state") != "completed" || job["fileRemovedAfterExtraction"] == true {
        return false;
    }
    let a = &job["archive"];
    job["needsPassword"] == true
        || a["needsPassword"] == true
        || matches!(text(a, "failureKind"), "passwordRequired" | "wrongPassword")
        || matches!(
            text(job, "archiveText"),
            "Password needed" | "Password required" | "Wrong password"
        )
        || matches!(
            text(a, "stateText"),
            "Password needed" | "Password required" | "Wrong password"
        )
}

pub(super) fn is_queued_waiting(job: &Value) -> bool {
    text(job, "state") == "queued" && job["isQueued"] == true
}

pub(super) fn can_queue(list: &List, job: &Value) -> bool {
    let id = text(job, "id");
    !id.is_empty() && is_queued_waiting(job) && list.quick_queue_jobs.contains(id)
}

/// Primary inline quick-action verb for a local job, independent of per-host
/// capability flags (`quick_folder`, `archive_actions`, `quick_queue_jobs`, `quick_float`).
pub(crate) fn quick_action(job: &Value) -> Option<&'static str> {
    if crate::filters::needs_refresh_url(job) {
        return Some("refreshUrl");
    }
    if needs_password(job) {
        return Some("password");
    }
    if is_queued_waiting(job) {
        return Some("queue");
    }
    let state = text(job, "state");
    if job["canPause"] == true && state != "failed" {
        return Some("pause");
    }
    if job["canResume"] == true {
        return Some("resume");
    }
    if job["canPause"] == true {
        return Some("pause");
    }
    if state == "completed" && job["fileRemovedAfterExtraction"] != true {
        return Some("folder");
    }
    None
}

pub(super) fn hit_job_id(hit: &str) -> Option<&str> {
    let rest = hit.strip_prefix("quick:")?;
    let (verb, id) = rest.split_once(':')?;
    (!verb.is_empty() && !id.is_empty()).then_some(id)
}

pub(super) fn row_hovered(hover: Option<&str>, action_id: &str, job_id: &str) -> bool {
    hover.is_some_and(|s| s == action_id || s == job_id || hit_job_id(s) == Some(job_id))
}

pub(super) fn verbs(
    list: &List,
    job: &Value,
    row_action: Option<&str>,
) -> ([&'static str; 2], usize) {
    let mut out = [""; 2];
    let mut len = 0;
    let primary = if row_action == Some("password") {
        Some("password")
    } else {
        super::quick_action(job)
    };
    if let Some(verb) = primary {
        let allowed = match verb {
            "folder" => list.quick_folder,
            "password" => list.archive_actions,
            "queue" => can_queue(list, job),
            _ => true,
        };
        if allowed {
            out[len] = verb;
            len += 1;
        }
    }
    if list.quick_float {
        out[len] = "float";
        len += 1;
    }
    (out, len)
}

pub(super) struct Buttons {
    items: [(Rect, &'static str); 2],
    len: usize,
}

impl Buttons {
    pub(super) const fn empty() -> Self {
        Self {
            items: [(Rect::new(0., 0., 0., 0.), ""); 2],
            len: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn as_slice(&self) -> &[(Rect, &'static str)] {
        &self.items[..self.len]
    }

    pub(super) fn left(&self) -> Option<f32> {
        self.as_slice().first().map(|(r, _)| r.x)
    }
}

pub(super) fn layout(
    view: Rect,
    row: Rect,
    verbs: &[&'static str],
    protected_right: f32,
) -> Buttons {
    if verbs.is_empty() || view.w <= 0. || view.h <= 0. {
        return Buttons::empty();
    }
    let y = row.cy() - BTN_H / 2.;
    let right = view.right() - RIGHT_INSET;
    let min_x = (protected_right + CLEARANCE).max(view.x + CLEARANCE);
    let mut out = Buttons::empty();
    if verbs.len() == 2 {
        let right_x = right - BTN_W;
        let left_x = right_x - BTN_GAP - BTN_W;
        if left_x >= min_x {
            out.items[0] = (Rect::new(left_x, y, BTN_W, BTN_H), verbs[0]);
            out.items[1] = (Rect::new(right_x, y, BTN_W, BTN_H), verbs[1]);
            out.len = 2;
            return out;
        }
    }
    let x = right - BTN_W;
    if x >= min_x {
        out.items[0] = (Rect::new(x, y, BTN_W, BTN_H), verbs[0]);
        out.len = 1;
    }
    out
}

pub(super) fn inline_action_geometry(
    p: &mut Painter<'_>,
    is_ext: bool,
    action: &str,
    title: &str,
    label: &str,
    left: f32,
    width: f32,
) -> (f32, f32, f32, bool) {
    // The mockup uses 11px Arial for buttons, with 7px padding
    // and a 1px border on either side. Allow for wider UI fonts.
    let reference_width: f32 = match action {
        "refreshUrl" => 79.578125,
        "password" => 92.4375,
        "extract" => 50.234375,
        _ => 0.,
    };
    let measured = p.measure(Face::Ui, 11., title) + 16.;
    let icon_only = is_ext || measured + 6. > width;
    let w = if icon_only {
        27.
    } else {
        measured.max(reference_width).min(width - 6.)
    };
    let text_width = (width - w - 6.).max(0.);
    let x = left
        + p.measure(ROW_TEXT_FACE, ROW_TEXT_SIZE, label)
            .min(text_width)
        + 6.;
    (x, w, text_width, icon_only)
}

pub(super) struct QueuedLayout {
    pub(super) rect: Rect,
    text_x: f32,
    text_w: f32,
    icon_cx: Option<f32>,
    chevron_cx: Option<f32>,
}

pub(super) fn queued_layout(
    p: &mut Painter<'_>,
    label: &str,
    left: f32,
    width: f32,
    button_cy: f32,
    has_bar: bool,
) -> Option<QueuedLayout> {
    if label.is_empty() || width < 12. {
        return None;
    }
    let h = if has_bar { QUEUED_H_BAR } else { QUEUED_H };
    let y = button_cy - h / 2.;
    let measured = p.measure(ROW_TEXT_FACE, ROW_TEXT_SIZE, label);
    let full_chrome =
        QUEUED_ICON + QUEUED_ICON_GAP + QUEUED_CHEVRON_GAP + QUEUED_CHEVRON + QUEUED_PAD_X;
    let short_chrome = QUEUED_CHEVRON_GAP + QUEUED_CHEVRON + QUEUED_PAD_X;

    if width >= full_chrome + 16. {
        let text_w = measured.min(width - full_chrome);
        let text_x = left + QUEUED_ICON + QUEUED_ICON_GAP;
        let chevron_cx = text_x + text_w + QUEUED_CHEVRON_GAP + QUEUED_CHEVRON / 2.;
        let w = (chevron_cx + QUEUED_CHEVRON / 2. + QUEUED_PAD_X - left).min(width);
        Some(QueuedLayout {
            rect: Rect::new(left, y, w, h),
            text_x,
            text_w,
            icon_cx: Some(left + QUEUED_ICON / 2.),
            chevron_cx: Some(chevron_cx),
        })
    } else if width >= short_chrome + 10. {
        let text_w = measured.min(width - short_chrome);
        let chevron_cx = left + text_w + QUEUED_CHEVRON_GAP + QUEUED_CHEVRON / 2.;
        let w = (chevron_cx + QUEUED_CHEVRON / 2. + QUEUED_PAD_X - left).min(width);
        Some(QueuedLayout {
            rect: Rect::new(left, y, w, h),
            text_x: left,
            text_w,
            icon_cx: None,
            chevron_cx: Some(chevron_cx),
        })
    } else {
        let text_w = measured.min(width);
        let w = text_w.max(12.).min(width);
        Some(QueuedLayout {
            rect: Rect::new(left, y, w, h),
            text_x: left,
            text_w,
            icon_cx: None,
            chevron_cx: None,
        })
    }
}

pub(super) struct RowControls<'a> {
    pub(super) view: Rect,
    pub(super) visible: &'a [(&'a Column, Rect)],
    pub(super) row: &'a Job<'a>,
    pub(super) has_parent: bool,
    pub(super) expandable: bool,
    pub(super) action: Option<(&'static str, &'static str)>,
    pub(super) clickable_queued: bool,
}

pub(super) fn protected_right(p: &mut Painter<'_>, ctx: &RowControls<'_>) -> f32 {
    let view = ctx.view;
    let row = ctx.row;
    let list = row.list;
    let j = row.j;
    let mut right = view.x;
    let mut protect = |x0: f32, x1: f32| {
        let a = x0.max(view.x);
        let b = x1.min(view.right());
        if b > a {
            right = right.max(b);
        }
    };
    for &(col, cell) in ctx.visible {
        match col.key {
            "name" if ctx.expandable => {
                let mut left = cell.x + 8.;
                if ctx.has_parent {
                    left += 16.;
                }
                let gutter = ctx
                    .visible
                    .iter()
                    .any(|(c, b)| c.key == "icon" && (b.right() - cell.x).abs() < 1. && b.w >= 28.);
                let center = if gutter { cell.x - 3. } else { left + 8. };
                protect(center - 12., center + 9.);
            }
            "status" if ctx.clickable_queued => {
                let label = row.cell("status");
                if let Some(q) = queued_layout(p, &label, cell.x + 8., cell.w - 16., 0., false) {
                    protect(q.rect.x, q.rect.right());
                }
            }
            "status" => {
                if let Some((verb, title)) = ctx.action {
                    let mut label = row.cell("status");
                    let f = row.progress();
                    if f > 0. && (f < 1. || row.seeding()) && label == "Downloading" {
                        label = format!(
                            "Downloading {:.1}%",
                            crate::inspector::downloading_percent(f)
                        );
                    }
                    let (bx, bw, _, _) = inline_action_geometry(
                        p,
                        false,
                        verb,
                        title,
                        &label,
                        cell.x + 8.,
                        cell.w - 16.,
                    );
                    protect(bx, bx + bw);
                }
            }
            "ext" => {
                let left = cell.x + 8.;
                let mut width = cell.w - 16.;
                let label = row.cell("ext");
                if list.show_extraction
                    && j["archive"]["id"].as_str().is_some_and(|s| !s.is_empty())
                {
                    let title = if width >= p.measure(ROW_TEXT_FACE, ROW_TEXT_SIZE, &label) + 78. {
                        "Details…"
                    } else {
                        "…"
                    };
                    let w = p.measure(Face::Ui, 11., title) + 16.;
                    let bx = left + width - w;
                    protect(bx, bx + w);
                    width = (width - w - 6.).max(0.);
                }
                if let Some(("password", title)) = ctx.action
                    && width >= 33.
                {
                    let (bx, bw, _, _) =
                        inline_action_geometry(p, true, "password", title, &label, left, width);
                    protect(bx, bx + bw);
                }
            }
            _ => {}
        }
    }
    right
}

pub(super) struct PaintStyle<'a> {
    pub(super) view: Rect,
    pub(super) hover: Option<&'a str>,
    pub(super) selected: bool,
    pub(super) dark: bool,
    pub(super) contrast: Option<SystemColors>,
}

pub(super) struct QueuedCell<'a> {
    pub(super) left: f32,
    pub(super) width: f32,
    pub(super) cy: f32,
    pub(super) button_cy: f32,
    pub(super) has_bar: bool,
    pub(super) label: &'a str,
    pub(super) color: Rgb,
    pub(super) ink: Rgb,
    pub(super) job_id: &'a str,
}

pub(super) fn draw_queued_status(
    p: &mut Painter<'_>,
    style: &PaintStyle<'_>,
    cell: &QueuedCell<'_>,
    hit: &mut dyn FnMut(Rect, &str),
) -> bool {
    let Some(q) = queued_layout(
        p,
        cell.label,
        cell.left,
        cell.width,
        cell.button_cy,
        cell.has_bar,
    ) else {
        return false;
    };
    let target = format!("quick:queue:{}", cell.job_id);
    let hot = style.hover == Some(target.as_str());
    let fg = if let Some(theme) = style.contrast {
        if style.selected {
            theme.highlight_text
        } else {
            cell.color
        }
    } else if hot {
        cell.ink
    } else {
        cell.color
    };
    if hot && style.contrast.is_none() {
        p.rbox_a(q.rect, 4., if style.dark { [255; 3] } else { [0; 3] }, 0.07);
    }
    if let Some(cx) = q.icon_cx {
        p.icon(ICON_QUEUE, QUEUED_ICON, cx, cell.button_cy, fg);
    }
    p.text(
        ROW_TEXT_FACE,
        ROW_TEXT_SIZE,
        q.text_x,
        cell.cy,
        cell.label,
        fg,
        q.text_w,
    );
    if hot && q.text_w > 0. {
        let (_, ascent) = p.text_metrics(ROW_TEXT_FACE, ROW_TEXT_SIZE);
        let underline_y = (cell.cy + ascent / 2. + 1.).min(q.rect.bottom() - 1.);
        p.fill(Rect::new(q.text_x, underline_y, q.text_w, 1.), fg);
    }
    if let Some(cx) = q.chevron_cx {
        p.icon(ICON_CHEVRON_RIGHT, QUEUED_CHEVRON, cx, cell.button_cy, fg);
    }
    button_hit(style.view, q.rect, hit, &target);
    true
}

fn verb_icon(verb: &str) -> &'static str {
    match verb {
        "pause" => ICON_PAUSE,
        "resume" => ICON_RESUME,
        "queue" => ICON_QUEUE,
        "folder" => ICON_FOLDER,
        "password" => ICON_PASSWORD,
        "refreshUrl" => ICON_REFRESH_URL,
        "float" => ICON_FLOAT,
        _ => ICON_QUEUE,
    }
}

pub(super) fn draw_buttons(
    p: &mut Painter<'_>,
    style: &PaintStyle<'_>,
    buttons: &Buttons,
    job_id: &str,
    hit: &mut dyn FnMut(Rect, &str),
) {
    for &(rect, verb) in buttons.as_slice() {
        let target = format!("quick:{verb}:{job_id}");
        let hot = style.hover == Some(target.as_str());
        let (bg, border, fg) = if let Some(theme) = style.contrast {
            if hot {
                (theme.highlight, theme.button_text, theme.highlight_text)
            } else {
                (theme.button_face, theme.button_text, theme.button_text)
            }
        } else if hot {
            (
                rgb(if style.dark { 0x353940 } else { 0xe5ebf2 }),
                rgb(if style.dark { 0x4b515b } else { 0xc3c9d1 }),
                rgb(if style.dark { 0xf2f2f2 } else { 0x16181d }),
            )
        } else {
            (
                rgb(if style.dark { 0x292929 } else { 0xffffff }),
                rgb(if style.dark { 0x3f434a } else { 0xd2d6dc }),
                rgb(if style.dark { 0xc8c8c8 } else { 0x3b424d }),
            )
        };
        p.frame(rect, 4., bg, border);
        p.icon(verb_icon(verb), 13., rect.cx(), rect.cy(), fg);
        button_hit(style.view, rect, hit, &target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::list::{HEADER, ROW, draw};
    use serde_json::json;

    #[test]
    fn quick_action_maps_job_states_and_capabilities() {
        for state in ["downloading", "connecting", "verifying", "retryWaiting"] {
            assert_eq!(
                quick_action(&json!({"state": state, "canPause": true})),
                Some("pause"),
                "{state}"
            );
            assert_eq!(
                quick_action(&json!({"state": state, "canPause": false})),
                None,
                "{state} without canPause"
            );
        }

        for state in ["paused", "cancelled", "failed"] {
            assert_eq!(
                quick_action(&json!({"state": state, "canResume": true})),
                Some("resume"),
                "{state}"
            );
        }

        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canPause": true,
                "canResume": true,
                "queueRetryAt": "2026-12-16T12:00:00Z"
            })),
            Some("resume")
        );
        assert_eq!(
            quick_action(&json!({"state": "failed", "canPause": true, "canResume": false})),
            Some("pause")
        );
        assert_eq!(
            quick_action(&json!({"state": "failed", "canPause": false, "canResume": false})),
            None
        );

        assert_eq!(
            quick_action(&json!({"state": "queued", "isQueued": true, "canPause": true})),
            Some("queue")
        );
        assert_eq!(
            quick_action(&json!({"state": "queued", "isQueued": false, "canPause": true})),
            Some("pause")
        );
        assert_eq!(
            quick_action(&json!({"state": "queued", "isQueued": false, "canPause": false})),
            None
        );

        for code in [401, 403, 404, 410] {
            assert_eq!(
                quick_action(&json!({
                    "state": "failed",
                    "canResume": true,
                    "failure": {"kind": "http", "httpStatus": code}
                })),
                Some("refreshUrl"),
                "HTTP {code}"
            );
        }
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "failure": {"kind": "expiredUrl"}
            })),
            Some("refreshUrl")
        );
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "isRemote": true,
                "failure": {"kind": "expiredUrl"}
            })),
            Some("resume")
        );
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "torrent": {"peers": 0},
                "failure": {"httpStatus": 403}
            })),
            Some("resume")
        );
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "remoteSource": {"provider": "torbox"},
                "failure": {"kind": "expiredUrl", "httpStatus": 410}
            })),
            Some("resume")
        );
        for url in [
            "remote://torbox/1",
            "REMOTE://torbox/1",
            "Remote://torbox/1",
        ] {
            assert_eq!(
                quick_action(&json!({
                    "state": "failed",
                    "canResume": true,
                    "url": url,
                    "failure": {"kind": "expiredUrl", "httpStatus": 410}
                })),
                Some("resume"),
                "{url}"
            );
        }
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "failure": {"kind": "forbidden", "message": "Local network destinations are blocked."}
            })),
            Some("resume")
        );
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "failure": {"kind": "forbidden", "httpStatus": 403, "message": "Local network proxy"}
            })),
            Some("refreshUrl")
        );
        assert_eq!(
            quick_action(&json!({
                "state": "failed",
                "canResume": true,
                "failure": {"kind": "drmProtected", "httpStatus": 403}
            })),
            Some("resume")
        );

        assert_eq!(
            quick_action(&json!({"state": "completed", "needsPassword": true})),
            Some("password")
        );
        assert_eq!(
            quick_action(&json!({
                "state": "completed",
                "archive": {"failureKind": "wrongPassword"}
            })),
            Some("password")
        );
        assert_eq!(
            quick_action(&json!({"state": "completed", "archiveText": "Password needed"})),
            Some("password")
        );
        assert_eq!(quick_action(&json!({"state": "completed"})), Some("folder"));
        assert_eq!(
            quick_action(&json!({
                "state": "completed",
                "fileRemovedAfterExtraction": true,
                "needsPassword": true
            })),
            None
        );
    }

    #[test]
    fn list_quick_flags_default_to_false_and_gate_verbs() {
        let mut list = List::default();
        assert!(!list.quick_enabled);
        assert!(!list.quick_folder);
        assert!(!list.archive_actions);
        assert!(list.quick_queue_jobs.is_empty());
        assert!(!list.quick_float);

        let completed = json!({"id": "c1", "state": "completed"});
        let locked = json!({"id": "p1", "state": "completed", "needsPassword": true});
        let queued = json!({"id": "q1", "state": "queued", "isQueued": true, "canPause": true});
        let queued_other =
            json!({"id": "q2", "state": "queued", "isQueued": true, "canPause": true});
        let active = json!({"id": "a1", "state": "downloading", "canPause": true});

        assert_eq!(verbs(&list, &completed, None).1, 0);
        assert_eq!(verbs(&list, &locked, None).1, 0);
        assert_eq!(verbs(&list, &completed, Some("password")).1, 0);
        assert_eq!(verbs(&list, &queued, None).1, 0);
        let (v, n) = verbs(&list, &active, None);
        assert_eq!(&v[..n], ["pause"]);

        list.quick_folder = true;
        list.archive_actions = true;
        list.quick_queue_jobs.insert("q1".into());
        list.quick_float = true;
        let (v, n) = verbs(&list, &completed, None);
        assert_eq!(&v[..n], ["folder", "float"]);
        let (v, n) = verbs(&list, &locked, None);
        assert_eq!(&v[..n], ["password", "float"]);
        let (v, n) = verbs(&list, &queued, None);
        assert_eq!(&v[..n], ["queue", "float"]);
        let (v, n) = verbs(&list, &queued_other, None);
        assert_eq!(&v[..n], ["float"]);
        let (v, n) = verbs(&list, &active, None);
        assert_eq!(&v[..n], ["pause", "float"]);
        let (v, n) = verbs(&list, &completed, Some("password"));
        assert_eq!(&v[..n], ["password", "float"]);
    }

    #[test]
    fn reconcile_keeps_live_quick_hover_and_retires_removed_or_hidden() {
        let mut list = List {
            groups: vec![json!({"id": "g1", "name": "Pack", "jobIds": ["m1", "m2"]})],
            hover: Some("quick:pause:j1".into()),
            ..Default::default()
        };
        let jobs = vec![
            json!({"id": "j1", "state": "downloading", "canPause": true}),
            json!({"id": "m1", "state": "completed"}),
            json!({"id": "m2", "state": "completed"}),
        ];
        list.reconcile(&jobs);
        assert_eq!(list.hover.as_deref(), Some("quick:pause:j1"));

        list.hover = Some("quick:folder:m1".into());
        list.reconcile(&jobs);
        assert!(list.hover.is_none());

        list.hover = Some("quick:pause:gone".into());
        list.reconcile(&jobs);
        assert!(list.hover.is_none());
    }

    #[cfg(windows)]
    fn render_hits(list: &mut List, jobs: &[Value], bounds: Rect) -> Vec<(Rect, String)> {
        render_hits_scaled(list, jobs, bounds, 1., true)
    }

    #[cfg(windows)]
    fn render_hits_scaled(
        list: &mut List,
        jobs: &[Value],
        bounds: Rect,
        scale: f32,
        dark: bool,
    ) -> Vec<(Rect, String)> {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bmp = Bitmap::new(
            (bounds.w * scale).ceil() as u32,
            (bounds.h * scale).ceil() as u32,
        );
        let mut hits = Vec::new();
        draw(
            &mut Painter::new(&mut bmp, &mut gfx, scale),
            bounds,
            list,
            jobs,
            dark,
            &mut |r, id| hits.push((r, id.to_owned())),
        );
        hits
    }

    #[cfg(windows)]
    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    #[cfg(windows)]
    #[test]
    fn quick_buttons_appear_only_on_hovered_or_selected_local_rows_and_respect_exclusions() {
        let jobs = vec![
            json!({"id": "dl", "fileName": "movie.mkv", "state": "downloading", "canPause": true, "receivedBytes": 50, "totalBytes": 100}),
            json!({"id": "paused", "fileName": "audio.flac", "state": "paused", "canResume": true, "receivedBytes": 20, "totalBytes": 100}),
            json!({"id": "queued", "fileName": "maps.zip", "state": "queued", "isQueued": true, "canPause": true}),
            json!({"id": "unqueued", "fileName": "wait.zip", "state": "queued", "isQueued": false, "canPause": true}),
            json!({"id": "done", "fileName": "book.pdf", "state": "completed", "receivedBytes": 100, "totalBytes": 100}),
            json!({"id": "m1", "fileName": "part1.rar", "state": "completed", "receivedBytes": 10, "totalBytes": 10}),
            json!({"id": "m2", "fileName": "part2.rar", "state": "completed", "receivedBytes": 10, "totalBytes": 10}),
            json!({"id": "tor", "fileName": "distro.iso", "state": "paused", "canResume": true, "torrent": {"hasMetadata": true, "fileCount": 2}}),
        ];
        let bounds = Rect::new(0., 0., 960., 440.);
        let mut list = List {
            groups: vec![json!({"id": "g1", "name": "Pack", "jobIds": ["m1", "m2"]})],
            provider: vec![
                json!({"id": "p1", "provider": "torbox", "state": "waiting", "name": "cloud.mkv"}),
            ],
            ..Default::default()
        };
        assert!(list.activate("torrent-expand:tor", &jobs, false, false));
        assert_eq!(list.torrent_reads(&jobs), ["tor"]);
        list.track_torrent_read("tor", Some("req".into()));
        assert!(list.torrent_reply(
            "req",
            &json!({"ok": true, "files": [
                {"index": 0, "path": "iso/readme.txt", "size": 100, "done": 100, "wanted": true},
                {"index": 1, "path": "iso/sums.txt", "size": 50, "done": 0, "wanted": true},
            ]})
        ));

        // Default flags (all false): no quick:* hits anywhere even when hovered/selected.
        list.selected.insert("dl".into());
        list.hover = Some("paused".into());
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(!hits.iter().any(|(_, id)| id.starts_with("quick:")));

        // Enable all flags: selected + hovered local rows get buttons, queued row gets clickable status.
        list.quick_enabled = true;
        list.quick_folder = true;
        list.archive_actions = true;
        list.quick_queue_jobs.insert("queued".into());
        list.quick_float = true;
        let hits = render_hits(&mut list, &jobs, bounds);
        let has = |target: &str| hits.iter().any(|(_, id)| id == target);
        assert!(has("quick:pause:dl"));
        assert!(has("quick:float:dl"));
        assert!(has("quick:resume:paused"));
        assert!(has("quick:float:paused"));
        // Queued row is neither hovered nor selected, yet its status is clickable.
        assert!(has("quick:queue:queued"));
        assert!(!has("quick:float:queued"));
        // Unqueued row in queued state does not get clickable queue status.
        assert!(!has("quick:queue:unqueued"));
        // Unhovered, unselected completed row has no quick buttons.
        assert!(!has("quick:folder:done"));
        assert!(!has("quick:float:done"));

        // Hovering a quick button keeps the row's quick buttons active.
        list.hover = Some("quick:resume:paused".into());
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(hits.iter().any(|(_, id)| id == "quick:resume:paused"));
        assert!(hits.iter().any(|(_, id)| id == "quick:float:paused"));

        // Hovering clickable queued status also keeps the queued row's quick tray active.
        list.hover = Some("quick:queue:queued".into());
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(hits.iter().any(|(_, id)| id == "quick:float:queued"));
        assert_eq!(
            hits.iter()
                .filter(|(_, id)| id == "quick:queue:queued")
                .count(),
            2
        );

        // Packages, provider rows, and torrent child rows never emit quick hits.
        list.clear();
        list.provider_selected.insert("p1".into());
        assert!(list.activate("package:g1", &jobs, false, false));
        list.hover = Some("package:g1".into());
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(!hits.iter().any(|(_, id)| id.starts_with("quick:")
            && (id.ends_with(":p1") || id.ends_with(":g1") || id.ends_with(":m1"))));

        list.clear();
        assert!(list.activate("torrent-file:tor:0", &jobs, false, false));
        list.hover = Some("torrent-file:tor:0".into());
        let hits = render_hits(&mut list, &jobs, bounds);
        let child_row = hits
            .iter()
            .find(|(_, id)| id == "torrent-file:tor:0")
            .unwrap()
            .0;
        assert!(
            !hits
                .iter()
                .any(|(r, id)| id.starts_with("quick:") && rects_overlap(*r, child_row))
        );

        // Selecting the parent torrent row emits quick hits on that parent row, not the child row.
        assert!(list.activate("row:tor", &jobs, false, false));
        let hits = render_hits(&mut list, &jobs, bounds);
        let parent_row = hits.iter().find(|(_, id)| id == "row:tor").unwrap().0;
        let tor_resume = hits
            .iter()
            .find(|(_, id)| id == "quick:resume:tor")
            .unwrap()
            .0;
        assert!(rects_overlap(tor_resume, parent_row));
        assert!(!rects_overlap(tor_resume, child_row));

        // Stale remote disables all quick hits (both buttons and clickable queued status).
        list.clear();
        list.selected.insert("dl".into());
        list.hover = Some("done".into());
        list.stale_remote = true;
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(!hits.iter().any(|(_, id)| id.starts_with("quick:")));
    }

    #[cfg(windows)]
    #[test]
    fn host_capability_flags_gate_folder_queue_and_float_independently() {
        let jobs = vec![
            json!({"id": "dl", "fileName": "a.bin", "state": "downloading", "canPause": true}),
            json!({"id": "q1", "fileName": "b.bin", "state": "queued", "isQueued": true, "canPause": true}),
            json!({"id": "done", "fileName": "c.bin", "state": "completed"}),
            json!({"id": "pw", "fileName": "d.7z", "state": "completed"}),
        ];
        let bounds = Rect::new(0., 0., 960., 220.);
        let mut list = List {
            quick_enabled: true,
            ..Default::default()
        };
        list.extraction
            .insert("pw".into(), "Password needed".into());
        list.select_all(&jobs);

        // Only quick_enabled: pause works; password/folder/queue/float are gated off.
        let hits = render_hits(&mut list, &jobs, bounds);
        let has = |t: &str| hits.iter().any(|(_, id)| id == t);
        assert!(has("quick:pause:dl"));
        assert!(!has("quick:password:pw"));
        assert!(!has("quick:folder:done"));
        assert!(!has("quick:queue:q1"));
        assert!(!hits.iter().any(|(_, id)| id.starts_with("quick:float:")));

        // Enable only float: completed and locked rows get float alone.
        list.quick_float = true;
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(hits.iter().any(|(_, id)| id == "quick:float:done"));
        assert!(hits.iter().any(|(_, id)| id == "quick:float:pw"));
        assert!(!hits.iter().any(|(_, id)| id == "quick:folder:done"));
        assert!(!hits.iter().any(|(_, id)| id == "quick:password:pw"));

        // Enable folder, password, and queue for q1.
        list.quick_folder = true;
        list.archive_actions = true;
        list.quick_queue_jobs.insert("q1".into());
        let hits = render_hits(&mut list, &jobs, bounds);
        assert!(hits.iter().any(|(_, id)| id == "quick:folder:done"));
        assert!(hits.iter().any(|(_, id)| id == "quick:password:pw"));
        assert!(hits.iter().any(|(_, id)| id == "quick:queue:q1"));
    }

    #[cfg(windows)]
    #[test]
    fn quick_buttons_never_cover_existing_actionable_hit_targets_or_marquee_gutter() {
        let jobs = vec![
            json!({
                "id": "expired",
                "fileName": "survey.zip",
                "state": "failed",
                "canResume": true,
                "receivedBytes": 72,
                "totalBytes": 100,
                "failure": {"kind": "http", "httpStatus": 403, "message": "HTTP 403"}
            }),
            json!({
                "id": "pw",
                "fileName": "locked.7z",
                "state": "completed",
                "receivedBytes": 100,
                "totalBytes": 100,
                "archive": {"id": "set1", "needsPassword": true}
            }),
            json!({
                "id": "q1",
                "fileName": "queued.mp4",
                "state": "queued",
                "isQueued": true,
                "canPause": true
            }),
            json!({
                "id": "tor",
                "fileName": "distro.iso",
                "state": "paused",
                "canResume": true,
                "torrent": {"hasMetadata": true, "fileCount": 2}
            }),
        ];

        for width in [960., 680., 520., 430., 360., 280., 180., 90.] {
            for scroll_x in [0., 120., 260.] {
                let bounds = Rect::new(0., 0., width, 260.);
                let mut list = List {
                    quick_enabled: true,
                    quick_folder: true,
                    archive_actions: true,
                    quick_queue_jobs: ["q1".to_owned()].into_iter().collect(),
                    quick_float: true,
                    show_extraction: true,
                    scroll_x,
                    ..Default::default()
                };
                list.select_all(&jobs);
                let hits = render_hits(&mut list, &jobs, bounds);
                let view = hits.iter().find(|(_, id)| id == "list:blank").unwrap().0;

                let quick_hits: Vec<_> = hits
                    .iter()
                    .filter(|(_, id)| id.starts_with("quick:"))
                    .collect();
                let other_controls: Vec<_> = hits
                    .iter()
                    .filter(|(_, id)| {
                        id.starts_with("refreshUrl:")
                            || id.starts_with("password:")
                            || id.starts_with("extract:")
                            || id.starts_with("archive.details:")
                            || id.starts_with("torrent-expand:")
                    })
                    .collect();

                for &(qr, qid) in &quick_hits {
                    assert!(
                        qr.x >= view.x && qr.right() <= view.right(),
                        "width={width} scroll_x={scroll_x} {qid}"
                    );
                    assert!(
                        qr.y >= view.y && qr.bottom() <= view.bottom(),
                        "width={width} scroll_x={scroll_x} {qid}"
                    );
                    for &(or, oid) in &other_controls {
                        assert!(
                            !rects_overlap(*qr, *or),
                            "width={width} scroll_x={scroll_x}: {qid} ({qr:?}) overlapped {oid} ({or:?})"
                        );
                    }
                }

                for (i, &(a, aid)) in quick_hits.iter().enumerate() {
                    for &(b, bid) in &quick_hits[i + 1..] {
                        assert!(
                            !rects_overlap(*a, *b),
                            "width={width} scroll_x={scroll_x}: {aid} ({a:?}) overlapped {bid} ({b:?})"
                        );
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn quick_buttons_preserve_row_geometry_and_truncate_overlapping_text_cleanly() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;

        let jobs = vec![json!({
            "id": "j1",
            "fileName": "very-long-download-filename-that-keeps-going.tar.zst",
            "state": "downloading",
            "canPause": true,
            "receivedBytes": 40,
            "totalBytes": 100,
            "isQueued": true,
            "queueId": 1,
            "description": "Long description text that reaches the right edge of the viewport"
        })];
        let mut queue_names = std::collections::HashMap::new();
        queue_names.insert(1, "Overnight Queue".into());

        for (dense, expected_row) in [(false, ROW), (true, 31.)] {
            let bounds = Rect::new(0., 0., 960., 120.);
            let mut list = List {
                dense,
                quick_enabled: true,
                quick_folder: true,
                archive_actions: true,
                quick_float: true,
                queue_names: queue_names.clone(),
                ..Default::default()
            };
            list.activate("row:j1", &jobs, false, false);

            let mut gfx = Gfx::new();
            let mut bmp = Bitmap::new(bounds.w as u32, bounds.h as u32);
            let mut hits = Vec::new();
            draw(
                &mut Painter::new(&mut bmp, &mut gfx, 1.),
                bounds,
                &mut list,
                &jobs,
                true,
                &mut |r, id| hits.push((r, id.to_owned())),
            );

            let row_hit = hits.iter().find(|(_, id)| id == "row:j1").unwrap().0;
            assert_eq!(row_hit.y, HEADER);
            assert_eq!(row_hit.h, expected_row);

            let pause = hits
                .iter()
                .find(|(_, id)| id == "quick:pause:j1")
                .unwrap()
                .0;
            let float = hits
                .iter()
                .find(|(_, id)| id == "quick:float:j1")
                .unwrap()
                .0;
            assert_eq!(pause.w, BTN_W);
            assert_eq!(pause.h, BTN_H);
            assert_eq!(float.w, BTN_W);
            assert_eq!(float.h, BTN_H);
            assert!(pause.right() < float.x);
            assert!(pause.y >= row_hit.y && pause.bottom() <= row_hit.bottom());
            assert!(float.right() <= bounds.right() - RIGHT_INSET);

            let bgra = |hex: u32| {
                let [r, g, b] = rgb(hex);
                [b, g, r, 255]
            };
            let sel_bg = bgra(0x2b3d51);
            let gap_x = (pause.x - 2.).floor() as usize;
            let stride = bmp.width as usize * 4;
            for y in (row_hit.y as usize + 4)..(row_hit.bottom() as usize - 4) {
                let i = y * stride + gap_x * 4;
                assert_eq!(
                    &bmp.pixels[i..i + 4],
                    &sel_bg,
                    "dense={dense}: text bled into quick-button gap at x={gap_x}, y={y}"
                );
            }
        }

        // Light mode + 150% scale renders cleanly with identical hit layout.
        let mut list = List {
            quick_enabled: true,
            quick_float: true,
            ..Default::default()
        };
        list.activate("row:j1", &jobs, false, false);
        let hits = render_hits_scaled(&mut list, &jobs, Rect::new(0., 0., 960., 120.), 1.5, false);
        assert!(hits.iter().any(|(_, id)| id == "quick:pause:j1"));
        assert!(hits.iter().any(|(_, id)| id == "quick:float:j1"));
    }

    #[cfg(windows)]
    #[test]
    fn clipped_partial_repaint_emits_identical_quick_and_queued_hits() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;

        let jobs = vec![
            json!({"id": "a", "fileName": "a.bin", "state": "downloading", "canPause": true, "receivedBytes": 10, "totalBytes": 100}),
            json!({"id": "b", "fileName": "b.bin", "state": "queued", "isQueued": true, "canPause": true}),
            json!({"id": "c", "fileName": "c.bin", "state": "completed", "receivedBytes": 50, "totalBytes": 50}),
        ];
        let bounds = Rect::new(0., 0., 960., 220.);
        let mut list = List {
            quick_enabled: true,
            quick_folder: true,
            archive_actions: true,
            quick_queue_jobs: ["b".to_owned()].into_iter().collect(),
            quick_float: true,
            hover: Some("c".into()),
            ..Default::default()
        };
        list.activate("row:a", &jobs, false, false);

        let mut gfx = Gfx::new();
        let mut full_bmp = Bitmap::new(bounds.w as u32, bounds.h as u32);
        let mut full_hits = Vec::new();
        draw(
            &mut Painter::new(&mut full_bmp, &mut gfx, 1.),
            bounds,
            &mut list,
            &jobs,
            true,
            &mut |r, id| full_hits.push((r, id.to_owned())),
        );

        let mut clip_bmp = Bitmap::new(bounds.w as u32, bounds.h as u32);
        let mut clip_hits = Vec::new();
        let mut p = Painter::new(&mut clip_bmp, &mut gfx, 1.);
        p.clip(Rect::new(0., HEADER, bounds.w, ROW));
        draw(&mut p, bounds, &mut list, &jobs, true, &mut |r, id| {
            clip_hits.push((r, id.to_owned()));
        });

        assert_eq!(clip_hits, full_hits);
        assert!(clip_hits.iter().any(|(_, id)| id == "quick:pause:a"));
        assert!(clip_hits.iter().any(|(_, id)| id == "quick:queue:b"));
        assert!(clip_hits.iter().any(|(_, id)| id == "quick:folder:c"));
        assert!(clip_hits.iter().any(|(_, id)| id == "quick:float:c"));
    }
}
