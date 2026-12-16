//! The dock owns its draft; the desktop correlates requests and routes responses.
//! Never keep a copy of a submitted archive password in the draft or pending state.
use super::{Dock, Inspector, Rect, Ui, string};
use crate::field_input::FieldInput;
use mdshared_ui::{
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldArea, FieldColors, FieldHit, FieldOutcome, TextField},
    theme::{DARK, LIGHT},
};
use serde_json::{Value, json};

const DOWN: &str = "inspector.limit";
const UP: &str = "inspector.uploadLimit";
const GOAL: &str = "inspector.goalValue";
const PASSWORD: &str = "inspector.password";
const APPLY: &str = "inspector.apply";
const SAVE: &str = "inspector.savePassword";
const CLEAR: &str = "inspector.clearPassword";
const COMPLETION: &str = "inspector.completion";
const SEQUENTIAL: &str = "inspector.sequential";
const OLDER_HOST: &str = "This server doesn't have that yet. Update Inbound there to use it.";
const UNCONFIRMED_CONTROLS: &str = "Torrent controls haven't been confirmed by the Host.";
const MAX_TORRENT_KB: u64 = 2_097_151;

pub(super) fn torrent_controls_reason(controls: Option<bool>) -> Option<&'static str> {
    match controls {
        Some(true) => None,
        Some(false) => Some(OLDER_HOST),
        None => Some(UNCONFIRMED_CONTROLS),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Files,
    Http,
    Torrent,
    Package,
}

impl Page {
    fn current(state: &Inspector, job: &Value) -> Option<Self> {
        if job["jobIds"].is_array() || job["children"].is_array() {
            (state.tab == 1).then_some(Self::Package)
        } else if job["torrent"].is_object() {
            match state.tab {
                1 => Some(Self::Files),
                5 => Some(Self::Torrent),
                _ => None,
            }
        } else {
            (state.tab == 2).then_some(Self::Http)
        }
    }
}

struct Input {
    id: &'static str,
    text: TextField,
    input: FieldInput,
    rect: Rect,
    enabled: bool,
}
impl Input {
    fn new(id: &'static str) -> Self {
        let mut text = TextField::new();
        if id == PASSWORD {
            text.set_secret(true)
        } else {
            text.set_undo(true)
        }
        Self {
            id,
            text,
            input: FieldInput::new().timer_name("inbound.inspector.edit"),
            rect: Rect::default(),
            enabled: false,
        }
    }
    fn text_rect(&self) -> Rect {
        let r = self.rect;
        Rect::new(r.x + 11., r.y, (r.w - 22.).max(1.), r.h)
    }
    fn area(&self, scale: f32) -> FieldArea {
        FieldArea::new(
            self.rect,
            FieldHit {
                area: self.text_rect(),
                face: Ui,
                size: 12.,
                scale,
            },
        )
    }
    fn set(&mut self, value: &str) {
        self.text.set_text(value);
    }
}

// The only snapshot retained across job broadcasts is the editable subset.
#[derive(Default, PartialEq)]
struct Options {
    down: String,
    up: String,
    goal: String,
    value: String,
    sequential: Option<bool>,
    completion: Option<bool>,
}
fn kb(v: &Value) -> String {
    let Some(bytes) = v.as_u64().filter(|n| *n > 0) else {
        return String::new();
    };
    let whole = bytes / 1024;
    if bytes % 1024 == 0 {
        return whole.to_string();
    }
    // 1/1024 has exactly ten decimal places. Avoid rounding large Int64 values.
    format!("{whole}.{:010}", (bytes % 1024) * 9_765_625)
        .trim_end_matches('0')
        .into()
}

fn bytes(text: &str, max: u64) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    let (whole, fraction) = text.split_once(['.', ',']).unwrap_or((text, ""));
    if (whole.is_empty() && fraction.is_empty())
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().ok()?
    };
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 18 {
        return None;
    }
    let decimals = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>().ok()?
    };
    let scale = 10u128.pow(fraction.len() as u32);
    let base = whole.checked_mul(1024)?;
    if base > max || decimals * 1024 > (max - base) as u128 * scale {
        return None;
    }
    let rounded = base + ((decimals * 1024 + scale / 2) / scale) as u64;
    (rounded > 0 || decimals == 0).then_some(rounded)
}

// WinUI TorrentControlRules.Problem / LimitBytes: empty clears (0), otherwise
// 1..=2,097,151 KB/s (never 0 or sub-1 KB/s).
fn torrent_bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    let (whole, fraction) = text.split_once(['.', ',']).unwrap_or((text, ""));
    if (whole.is_empty() && fraction.is_empty())
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().ok()?
    };
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 18 {
        return None;
    }
    let decimals = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>().ok()?
    };
    if whole == 0 || whole > MAX_TORRENT_KB || (whole == MAX_TORRENT_KB && decimals > 0) {
        return None;
    }
    let scale = 10u128.pow(fraction.len() as u32);
    let base = whole.checked_mul(1024)?;
    Some(base + ((decimals * 1024 + scale / 2) / scale) as u64)
}

impl Options {
    fn read(page: Page, v: &Value, global: Option<bool>) -> Self {
        match page {
            Page::Http => Self {
                down: kb(&v["speedLimitBytesPerSecond"]),
                completion: v["showCompletionDialog"].as_bool().or(global),
                ..Self::default()
            },
            Page::Torrent => {
                let goal = string(&v["seedGoal"]);
                Self {
                    down: kb(&v["downloadLimit"]),
                    up: kb(&v["uploadLimit"]),
                    goal: goal.into(),
                    value: v["seedGoalValue"]
                        .as_f64()
                        .filter(|_| matches!(goal, "ratio" | "hours"))
                        .map(|n| n.to_string())
                        .unwrap_or_default(),
                    sequential: v["sequential"].as_bool(),
                    completion: None,
                }
            }
            Page::Package | Page::Files => Self::default(),
        }
    }
}

#[derive(Clone, Copy)]
enum Pending {
    Speed,
    Completion(bool),
    Torrent,
    Password(bool),
}
impl Pending {
    fn kinds(self) -> (&'static str, &'static str) {
        match self {
            Self::Speed | Self::Completion(_) => ("job.update", "job.actionResult"),
            Self::Torrent => ("torrent.setOptions", "torrent.optionsResult"),
            Self::Password(_) => ("archive.setPassword", "archive.actionResult"),
        }
    }
}

#[derive(Default)]
pub struct Edit {
    page: Option<Page>,
    id: String,
    inputs: Vec<Input>,
    focus: Option<usize>,
    caret: Option<Rect>,
    can_limit: bool,
    source: Options,
    goal: String,
    sequential: Option<bool>,
    completion: Option<bool>,
    notice: &'static str,
    error: bool,
    pending: Option<Pending>,
    // A keypress queues only an action identifier, never password text.
    queued: Option<&'static str>,
    viewport: Rect,
}

impl Edit {
    pub(super) fn prepare(&mut self, state: &Inspector, job: &Value) {
        let page = Page::current(state, job);
        let id = string(&job["id"]);
        if self.page != page || self.id != id {
            *self = Self::default();
            if page.is_none() {
                return;
            }
            self.page = page;
            self.id = id.into();
            let ids: &[&'static str] = match page {
                Some(Page::Files) => &["inspector.filter"],
                Some(Page::Http) => &[DOWN],
                Some(Page::Torrent) => &[DOWN, UP, GOAL],
                Some(Page::Package) => &[PASSWORD],
                None => &[],
            };
            self.inputs = ids.iter().copied().map(Input::new).collect();
            if page == Some(Page::Files) {
                self.inputs[0].set(&state.filter);
            }
        }
        let Some(page) = page else { return };
        self.caret = None;
        for e in &mut self.inputs {
            e.enabled = false
        }
        self.can_limit = match page {
            Page::Torrent => state.torrent_controls == Some(true),
            Page::Http => job["canChangeSpeedLimit"] == true && job["isTerminal"] != true,
            Page::Package | Page::Files => false,
        };
        if page == Page::Torrent
            && self.can_limit
            && self.error
            && matches!(self.notice, OLDER_HOST | UNCONFIRMED_CONTROLS)
        {
            self.notice = "";
            self.error = false;
        }
        if matches!(page, Page::Package | Page::Files) || self.pending.is_some() {
            return;
        }
        let v = if page == Page::Torrent {
            let options = state.data("options");
            if options["seedGoal"].is_string()
                && (options["jobId"].is_null() || options["jobId"] == id)
            {
                options
            } else {
                &job["torrent"]
            }
        } else {
            job
        };
        let next = Options::read(page, v, state.global_completion);
        if next == self.source {
            return;
        }
        // Refresh clean fields independently; a late options reply must not erase typing.
        if self.inputs[0].text.text() == self.source.down && next.down != self.source.down {
            self.inputs[0].set(&next.down)
        }
        if page == Page::Torrent {
            if self.inputs[1].text.text() == self.source.up && next.up != self.source.up {
                self.inputs[1].set(&next.up)
            }
            if self.goal == self.source.goal && self.inputs[2].text.text() == self.source.value {
                self.goal = next.goal.clone();
                self.inputs[2].set(&next.value);
            }
            if self.sequential == self.source.sequential {
                self.sequential = next.sequential
            }
        }
        self.completion = next.completion;
        self.source = next;
    }
    pub(super) fn goal(&self) -> &str {
        &self.goal
    }
    pub(super) fn completion(&self) -> Option<bool> {
        self.completion
    }
    pub(super) fn sequential(&self) -> Option<bool> {
        self.sequential
    }
    pub(super) fn can_apply(&self) -> bool {
        self.can_limit && self.pending.is_none()
    }
    fn focus(&mut self, next: Option<usize>) {
        if self.focus == next {
            return;
        }
        if let Some(i) = self.focus {
            let e = &mut self.inputs[i];
            e.text.set_preedit(None);
            e.input.cancel();
        }
        self.focus = next;
        self.caret = None;
    }
    pub(super) fn field(&mut self, d: &mut Dock<'_, '_>, r: Rect, hint: &str, id: &str) {
        let Some(i) = self.inputs.iter().position(|e| e.id == id) else {
            return;
        };
        let e = &mut self.inputs[i];
        e.rect = r;
        let enabled = self.pending.is_none()
            && match id {
                DOWN | UP => self.can_limit,
                GOAL => self.can_limit && matches!(self.goal.as_str(), "ratio" | "hours"),
                _ => true,
            };
        e.enabled = enabled && r.bottom() > d.view.y && r.y < d.view.bottom();
        let focused = e.enabled && self.focus == Some(i);
        d.p.frame(
            r,
            5.,
            if d.dark { [29; 3] } else { [255; 3] },
            if focused { d.accent } else { d.line },
        );
        let palette = if d.dark { DARK } else { LIGHT };
        let area = e.text_rect();
        let caret = e.text.draw_with_caret(
            d.p,
            area,
            Ui,
            12.,
            &FieldColors {
                text: if enabled { d.ink } else { d.muted },
                placeholder: if d.dark { [118; 3] } else { [112; 3] },
                selection: palette.selection,
                caret: d.ink,
            },
            hint,
            focused,
            true,
        );
        if focused {
            self.caret = Some(caret)
        }
        if enabled {
            d.target(r, id)
        }
    }
    pub(super) fn finish(&mut self, d: &mut Dock<'_, '_>, bounds: Rect) {
        self.viewport = d.view;
        if let Some(i) = self.focus {
            if !self.inputs[i].enabled {
                self.focus(None);
                return;
            }
            self.inputs[i]
                .input
                .draw_menu(d.p, if d.dark { &DARK } else { &LIGHT }, bounds);
        }
    }
    pub(super) fn message(&self, d: &mut Dock<'_, '_>, r: Rect) -> f32 {
        if self.notice.is_empty() {
            return r.y;
        }
        r.y + 10.
            + d.p.paragraph(
                Ui,
                12.,
                r.x,
                r.y + 5.,
                r.w,
                self.notice,
                if self.error { d.error } else { d.muted },
            )
    }
    fn alert(&mut self, msg: &'static str) {
        self.notice = msg;
        self.error = true;
    }
    fn torrent_patch(&self) -> Result<Value, &'static str> {
        let mut patch = json!({"jobId":self.id});
        for (i, key, old) in [
            (0, "downloadLimit", &self.source.down),
            (1, "uploadLimit", &self.source.up),
        ] {
            let text = self.inputs[i].text.text().trim();
            if text != old.as_str() {
                let n = torrent_bytes(text)
                    .ok_or("Enter a limit from 1 to 2,097,151 KB/s, or leave it empty for none.")?;
                patch[key] = n.into();
            }
        }
        let value = self.inputs[2].text.text();
        if self.goal != self.source.goal || value != self.source.value {
            patch["seedGoal"] = self.goal.as_str().into();
            let n = value.trim().replace(',', ".").parse::<f64>().ok();
            match self.goal.as_str() {
                "global" | "never" => {}
                "ratio" => {
                    patch["seedGoalValue"] = n
                        .filter(|n| (0.01..=100.).contains(n))
                        .ok_or("Enter a ratio from 0.01 to 100.")?
                        .into()
                }
                "hours" => {
                    patch["seedGoalValue"] = n
                        .filter(|n| (0.1..=8760.).contains(n))
                        .ok_or("Enter hours from 0.1 to 8760.")?
                        .into()
                }
                _ => return Err("Choose a seeding goal."),
            }
        }
        if self.sequential != self.source.sequential {
            patch["sequential"] = self.sequential.into()
        }
        Ok(patch)
    }
    fn action(&mut self, id: &str) -> Option<(String, Value)> {
        let page = self.page?;
        if self.pending.is_some() || self.id.is_empty() {
            return None;
        }
        if let Some(i) = self.inputs.iter().position(|e| e.id == id && e.enabled) {
            self.focus(Some(i));
            return None;
        }
        let (pending, body) = match (page, id) {
            (Page::Http, COMPLETION) => {
                let on = !self.completion.unwrap_or(false);
                self.completion = Some(on);
                (
                    Pending::Completion(on),
                    json!({"jobId":self.id,"showCompletionDialog":on}),
                )
            }
            (Page::Http, APPLY) if self.can_limit => {
                let Some(n) = bytes(self.inputs[0].text.text(), i64::MAX as u64) else {
                    self.alert("Enter a valid speed in KB/s, or leave it blank for unlimited.");
                    return None;
                };
                (
                    Pending::Speed,
                    json!({"jobId":self.id,"speedLimitBytesPerSecond":n}),
                )
            }
            (Page::Torrent, SEQUENTIAL) if self.can_limit => {
                self.sequential = Some(!self.sequential.unwrap_or(false));
                self.notice = "";
                return None;
            }
            (Page::Torrent, APPLY) if self.can_limit => {
                let patch = match self.torrent_patch() {
                    Ok(v) => v,
                    Err(msg) => {
                        self.alert(msg);
                        return None;
                    }
                };
                if patch.as_object()?.len() == 1 {
                    self.notice = "No changes to apply.";
                    self.error = false;
                    return None;
                }
                (Pending::Torrent, patch)
            }
            (Page::Torrent, _) if self.can_limit && id.starts_with("inspector.goal:") => {
                let goal = id.strip_prefix("inspector.goal:")?;
                if !matches!(goal, "global" | "never" | "ratio" | "hours") {
                    return None;
                }
                if self.goal != goal {
                    self.goal = goal.into();
                    self.inputs[2].set(if goal == self.source.goal {
                        &self.source.value
                    } else {
                        ""
                    });
                }
                self.focus(matches!(goal, "hours" | "ratio").then_some(2));
                self.notice = "";
                return None;
            }
            (Page::Package, SAVE | CLEAR) => {
                let password = &mut self.inputs[0].text;
                if id == SAVE && password.is_empty() {
                    self.alert("Enter an archive password before saving.");
                    return None;
                }
                let body =
                    json!({"packageId":self.id,"password":if id==CLEAR{""}else{password.text()}});
                password.clear();
                (Pending::Password(id == SAVE), body)
            }
            _ => return None,
        };
        self.focus(None);
        self.pending = Some(pending);
        self.notice = "Saving…";
        self.error = false;
        Some((pending.kinds().0.into(), body))
    }
    fn reply(&mut self, kind: &str, body: &Value) {
        let Some(pending) = self.pending else { return };
        let (request, result) = pending.kinds();
        if kind != request && kind != result && kind != "error" {
            return;
        }
        let returned = match pending {
            Pending::Speed | Pending::Completion(_) => &body["job"]["id"],
            Pending::Torrent => &body["options"]["jobId"],
            Pending::Password(_) => &body["set"]["packageId"],
        };
        if let Some(id) = returned.as_str()
            && !id.eq_ignore_ascii_case(&self.id)
        {
            return;
        }
        self.pending = None;
        if body["ok"] != true || kind == "error" {
            if matches!(pending, Pending::Completion(_)) {
                self.completion = self.source.completion
            }
            self.alert(match pending {
                Pending::Password(true) => "The password wasn’t saved. Enter it again to retry.",
                Pending::Password(false) => "The password wasn’t cleared.",
                _ => "The change wasn’t saved. Check the values and try again.",
            });
            return;
        }
        self.notice = match pending {
            Pending::Password(true) => "Archive password saved for this package.",
            Pending::Password(false) => "Archive password cleared.",
            Pending::Completion(on) => {
                self.completion = Some(on);
                "Completion setting saved."
            }
            Pending::Speed => {
                if body["job"].is_object() {
                    self.inputs[0].set(&kb(&body["job"]["speedLimitBytesPerSecond"]));
                }
                "Speed limit saved."
            }
            Pending::Torrent => {
                if body["options"].is_object() {
                    let saved = Options::read(Page::Torrent, &body["options"], None);
                    self.inputs[0].set(&saved.down);
                    self.inputs[1].set(&saved.up);
                    self.inputs[2].set(&saved.value);
                    self.goal = saved.goal.clone();
                    self.sequential = saved.sequential;
                    self.source = saved;
                }
                if body["running"] == false {
                    "Saved. Changes apply when the torrent starts."
                } else {
                    "Torrent options saved."
                }
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind(state: &mut Inspector, job: &Value) {
        let mut edit = std::mem::take(&mut state.edit);
        edit.prepare(state, job);
        state.edit = edit;
    }
    #[test]
    fn kilobytes_round_trip_and_reject_overflow_or_accidental_unlimited() {
        for max in [i32::MAX as u64, i64::MAX as u64] {
            for n in [0, 1, 512, 1025, max - 1, max] {
                assert_eq!(bytes(&kb(&json!(n)), max), Some(n));
            }
            assert_eq!(bytes(&kb(&json!(max + 1)), max), None);
        }
        assert_eq!(bytes(" 1,5 ", 2048), Some(1536));
        assert_eq!(bytes("0.00048828125", 2048), Some(1));
        for bad in [".", "-1", "NaN", "1e99", "0.00001", "1.2.3", "2.0001"] {
            assert_eq!(bytes(bad, 2048), None)
        }
    }

    #[test]
    fn inherited_completion_is_immediate_and_independent_of_unsaved_speed() {
        let mut s = Inspector {
            tab: 2,
            global_completion: Some(true),
            ..Default::default()
        };
        let mut job = json!({"id":"a","showCompletionDialog":null,"canChangeSpeedLimit":true,"speedLimitBytesPerSecond":2048});
        bind(&mut s, &job);
        assert_eq!(s.edit.completion(), Some(true));
        s.edit.inputs[0].set("1.25");
        let (kind, body) = s.edit_action(COMPLETION).unwrap();
        assert_eq!(kind, "job.update");
        assert_eq!(body, json!({"jobId":"a","showCompletionDialog":false}));
        assert!(s.edit_action(APPLY).is_none());
        s.edit_reply("job.actionResult", &json!({"ok":true,"job":{"id":"other"}}));
        assert!(s.edit.pending.is_some());
        s.edit_reply("error", &Value::Null);
        assert_eq!(s.edit.completion(), Some(true));
        job["speedLimitBytesPerSecond"] = json!(512);
        bind(&mut s, &job);
        assert_eq!(
            s.edit_action(APPLY).unwrap().1,
            json!({"jobId":"a","speedLimitBytesPerSecond":1280})
        );
        s.edit_reply("job.actionResult", &json!({"ok":true}));
        job["canChangeSpeedLimit"] = false.into();
        bind(&mut s, &job);
        assert!(s.edit_action(APPLY).is_none());
        assert!(s.edit_action(COMPLETION).is_some());
    }

    #[test]
    fn torrent_edits_are_sparse_and_only_set_values_for_numeric_goals() {
        let mut s = Inspector {
            tab: 5,
            torrent_controls: Some(true),
            ..Default::default()
        };
        let job = json!({"id":"t","torrent":{"seedGoal":"global","sequential":false}});
        bind(&mut s, &job);
        s.edit.inputs[0].set("1");
        s.options = json!({"ok":true,"options":{"jobId":"t","seedGoal":"global","downloadLimit":4096,"uploadLimit":512,"sequential":false}});
        bind(&mut s, &job);
        assert_eq!(s.edit.inputs[0].text.text(), "1");
        assert_eq!(s.edit.inputs[1].text.text(), "0.5");
        s.edit.inputs[1].text.clear();
        s.edit_action(SEQUENTIAL);
        s.edit_action("inspector.goal:hours");
        s.edit.inputs[2].set("8761");
        assert!(s.edit_action(APPLY).is_none());
        s.edit.inputs[2].set("0.5");
        let (kind, patch) = s.edit_action(APPLY).unwrap();
        assert_eq!(kind, "torrent.setOptions");
        assert_eq!(
            patch,
            json!({"jobId":"t","downloadLimit":1024,"uploadLimit":0,"seedGoal":"hours","seedGoalValue":0.5,"sequential":true})
        );
        s.edit_reply("torrent.optionsResult", &json!({"ok":true,"options":patch}));
        bind(&mut s, &job);
        s.edit_action("inspector.goal:ratio");
        s.edit.inputs[2].set("0.001");
        assert!(s.edit_action(APPLY).is_none());
        s.edit_action("inspector.goal:never");
        assert_eq!(
            s.edit_action(APPLY).unwrap().1,
            json!({"jobId":"t","seedGoal":"never"})
        );
    }

    #[test]
    fn torrent_rate_validation_matches_winui_and_preserves_existing_values() {
        assert_eq!(torrent_bytes(""), Some(0));
        assert_eq!(torrent_bytes("   "), Some(0));
        assert_eq!(torrent_bytes("1"), Some(1024));
        assert_eq!(torrent_bytes("1,5"), Some(1536));
        assert_eq!(torrent_bytes("2097151"), Some(2_147_482_624));
        assert_eq!(torrent_bytes("2097151.00"), Some(2_147_482_624));
        for bad in [
            "0",
            "0.0",
            "0.5",
            "0.9999",
            "2097151.0001",
            "2097151.5",
            "2097152",
            "-1",
            ".",
            "abc",
        ] {
            assert_eq!(torrent_bytes(bad), None, "expected rejection for {bad}");
        }

        let mut s = Inspector {
            tab: 5,
            torrent_controls: Some(true),
            options: json!({
                "ok": true,
                "options": {
                    "jobId": "t",
                    "downloadLimit": i32::MAX,
                    "uploadLimit": 512,
                    "seedGoal": "global",
                    "sequential": false
                }
            }),
            ..Default::default()
        };
        let job = json!({"id":"t","torrent":{"seedGoal":"global","sequential":false}});
        bind(&mut s, &job);
        assert_eq!(s.edit.inputs[0].text.text(), "2097151.9990234375");
        assert_eq!(s.edit.inputs[1].text.text(), "0.5");

        // Untouched legacy/boundary values are preserved when editing another option.
        assert_eq!(s.edit_action(SEQUENTIAL), None);
        let (kind, patch) = s.edit_action(APPLY).unwrap();
        assert_eq!(kind, "torrent.setOptions");
        assert_eq!(patch, json!({"jobId":"t","sequential":true}));
        s.edit_reply(
            "torrent.optionsResult",
            &json!({
                "ok": true,
                "options": {
                    "jobId": "t",
                    "downloadLimit": i32::MAX,
                    "uploadLimit": 512,
                    "seedGoal": "global",
                    "sequential": true
                }
            }),
        );

        // New invalid rates are rejected with WinUI's message.
        for bad in ["0", "0.75", "2097151.5", "2097152"] {
            s.edit.inputs[1].set(bad);
            assert!(s.edit_action(APPLY).is_none(), "should reject {bad}");
            assert_eq!(
                s.edit.notice,
                "Enter a limit from 1 to 2,097,151 KB/s, or leave it empty for none."
            );
            assert!(s.edit.error);
        }

        // Clearing an existing sub-1 KB/s value sends 0 while preserving untouched downloadLimit.
        s.edit.inputs[1].set("");
        assert_eq!(
            s.edit_action(APPLY).unwrap().1,
            json!({"jobId":"t","uploadLimit":0})
        );
    }

    #[test]
    fn torrent_options_are_gated_until_confirmed_and_on_older_hosts() {
        let job = json!({
            "id": "t",
            "torrent": {"downloadLimit": 2048, "seedGoal": "global", "sequential": false}
        });
        let mut s = Inspector {
            tab: 5,
            ..Default::default()
        };
        bind(&mut s, &job);
        assert!(!s.edit.can_apply());
        assert_eq!(s.edit_action(SEQUENTIAL), None);
        assert_eq!(s.edit.notice, UNCONFIRMED_CONTROLS);
        assert_eq!(s.edit.sequential(), Some(false));
        assert_eq!(s.edit_action("inspector.goal:never"), None);
        assert_eq!(s.edit.goal(), "global");
        s.edit.queued = Some(APPLY);
        assert!(s.take_request().is_none());

        s.torrent_controls = Some(false);
        bind(&mut s, &job);
        assert!(!s.edit.can_apply());
        assert_eq!(s.edit_action(APPLY), None);
        assert_eq!(s.edit.notice, OLDER_HOST);
        assert_eq!(s.edit.inputs[0].text.text(), "2");

        // Confirming support clears the gate alert and re-enables editing.
        s.torrent_controls = Some(true);
        bind(&mut s, &job);
        assert!(s.edit.can_apply());
        assert!(s.edit.notice.is_empty());
        assert_eq!(s.edit_action(SEQUENTIAL), None);
        let (kind, body) = s.edit_action(APPLY).unwrap();
        assert_eq!(kind, "torrent.setOptions");
        assert_eq!(body, json!({"jobId":"t","sequential":true}));

        // An Unknown message type error reply downgrades torrent_controls to Older Host.
        s.edit_reply(
            "error",
            &json!({"message":"Unknown message type 'torrent.setOptions'."}),
        );
        assert_eq!(s.torrent_controls, Some(false));
        assert!(!s.edit.can_apply());
        assert_eq!(s.edit.notice, OLDER_HOST);
    }

    #[test]
    fn file_filter_keeps_selection_history_across_refresh_without_writing_options() {
        let mut s = Inspector {
            tab: 1,
            filter: "file".into(),
            ..Default::default()
        };
        let job = json!({"id":"t","torrent":{}});
        bind(&mut s, &job);
        s.edit.inputs[0].enabled = true;
        assert!(s.edit_action("inspector.filter").is_none());
        assert!(s.filtering_files());
        let field = &mut s.edit.inputs[0].text;
        field.select_all();
        assert!(field.insert("file-3"));
        s.filter = field.text().into();
        bind(&mut s, &job);
        assert!(s.filtering_files());
        let field = &mut s.edit.inputs[0].text;
        assert!(field.undo());
        assert_eq!(field.text(), "file");
        assert!(field.redo());
        assert_eq!(field.text(), "file-3");
        assert!(s.edit_action(APPLY).is_none());
        assert!(s.take_request().is_none());
    }

    #[test]
    fn password_is_masked_not_exportable_consumed_once_and_never_retargeted() {
        let mut s = Inspector {
            tab: 1,
            ..Default::default()
        };
        let a = json!({"id":"a","jobIds":[]});
        bind(&mut s, &a);
        assert!(s.edit_action(SAVE).is_none());
        let text = &mut s.edit.inputs[0].text;
        assert!(text.is_secret());
        text.insert(" x ");
        text.select_all();
        assert!(text.selection_for_export().is_none());
        assert!(!text.display().contains('x'));
        assert!(!text.can_undo());
        s.edit.queued = Some(SAVE);
        let (kind, body) = s.take_request().unwrap();
        assert_eq!(kind, "archive.setPassword");
        assert!(body["packageId"] == "a" && body["password"] == " x ");
        assert!(s.edit.inputs[0].text.is_empty() && s.take_request().is_none());
        s.edit_reply(
            "archive.actionResult",
            &json!({"ok":false,"error":"untrusted host text"}),
        );
        assert!(!s.edit.notice.contains("untrusted"));
        assert!(s.edit_action(CLEAR).unwrap().1["password"] == "");
        s.edit_reply("archive.actionResult", &json!({"ok":true}));
        s.edit.inputs[0].text.insert("y");
        s.edit.queued = Some(SAVE);
        bind(&mut s, &json!({"id":"b","jobIds":[]}));
        assert!(s.take_request().is_none() && s.edit.inputs[0].text.is_empty());
        s.edit.inputs[0].text.insert("z");
        s.tab = 0;
        assert!(s.edit_action(SAVE).is_none() && s.edit.inputs.is_empty());
    }
}

impl Inspector {
    pub fn filtering_files(&self) -> bool {
        self.tab == 1 && self.edit.page == Some(Page::Files) && self.edit.focus.is_some()
    }
    fn on_edit_tab(&self) -> bool {
        matches!(
            (self.edit.page, self.tab),
            (Some(Page::Package | Page::Files), 1)
                | (Some(Page::Http), 2)
                | (Some(Page::Torrent), 5)
        )
    }
    /// Returns a command directly for a click; local focus/choice changes return None.
    pub fn edit_action(&mut self, id: &str) -> Option<(String, Value)> {
        if !self.on_edit_tab() {
            self.edit = Edit::default();
            return None;
        }
        if self.edit.page == Some(Page::Torrent) {
            let reason = torrent_controls_reason(self.torrent_controls);
            self.edit.can_limit = reason.is_none();
            if let Some(msg) = reason {
                self.edit.focus(None);
                self.edit.alert(msg);
                return None;
            }
        }
        self.edit.action(id)
    }
    /// Drain after edit_event. The caller owns and sends the returned payload once.
    pub fn take_request(&mut self) -> Option<(String, Value)> {
        let action = self.edit.queued.take()?;
        self.edit_action(action)
    }
    pub fn edit_caret(&self) -> Option<Rect> {
        self.on_edit_tab().then_some(self.edit.caret).flatten()
    }
    /// Route only correlated replies to writes issued by this editor.
    pub fn edit_reply(&mut self, kind: &str, body: &Value) {
        if !self.on_edit_tab() {
            self.edit = Edit::default();
            return;
        }
        if matches!(self.edit.pending, Some(Pending::Torrent))
            && (kind == "error" || body["ok"] != true)
            && [body["message"].as_str(), body["error"].as_str()]
                .into_iter()
                .flatten()
                .any(|s| s.trim().starts_with("Unknown message type"))
        {
            self.torrent_controls = Some(false);
            self.edit.can_limit = false;
            self.edit.pending = None;
            self.edit.alert(OLDER_HOST);
            return;
        }
        if matches!(kind, "torrent.optionsResult" | "torrent.setOptions")
            && matches!(self.edit.pending, Some(Pending::Torrent))
            && body["ok"] == true
            && body["options"]["jobId"] == self.edit.id.as_str()
        {
            self.options = body.clone();
        }
        self.edit.reply(kind, body)
    }
    pub fn edit_timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if self.on_edit_tab()
            && let Some(i) = self.edit.focus
        {
            let e = &mut self.edit.inputs[i];
            let area = e.area(cx.scale());
            e.input.on_timer(cx, &mut e.text, area, name);
        }
    }
    pub fn edit_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.on_edit_tab() {
            if self.edit.page.is_some() {
                self.edit = Edit::default()
            }
            return false;
        }
        if self.edit.page == Some(Page::Torrent) && self.torrent_controls != Some(true) {
            self.edit.can_limit = false;
            if self.edit.focus.is_some() {
                cx.cancel_ime_composition();
                cx.set_ime_focus(None);
                self.edit.focus(None);
                cx.request_redraw_all();
            }
            return false;
        }
        let edit = &mut self.edit;
        if edit.pending.is_some() {
            return false;
        }
        if let Event::Press { x, y, .. } = event
            && !edit.viewport.contains(*x, *y)
            && !edit.inputs.iter().any(|e| e.input.menu_open())
        {
            if edit.focus.is_some() {
                cx.cancel_ime_composition();
                cx.set_ime_focus(None);
                edit.focus(None);
                cx.request_redraw_all();
            }
            return false;
        }
        if let Some(i) = edit.focus {
            cx.set_ime_focus(Some(edit.caret.unwrap_or(Rect::new(0., 0., -1., -1.))));
            if let Event::Key(key) = event
                && !edit.inputs[i].input.menu_open()
                && edit.inputs[i].text.preedit().is_none()
            {
                match key.name.as_ref() {
                    Some(KeyName::Enter | KeyName::Escape | KeyName::Tab | KeyName::F(6))
                        if edit.page == Some(Page::Files) =>
                    {
                        edit.focus(None);
                        cx.set_ime_focus(None);
                        cx.request_redraw_all();
                        return !matches!(key.name, Some(KeyName::Tab | KeyName::F(6)));
                    }
                    Some(KeyName::Enter) => {
                        if !key.repeat {
                            edit.queued = Some(if edit.page == Some(Page::Package) {
                                SAVE
                            } else {
                                APPLY
                            })
                        }
                        cx.request_redraw_all();
                        return true;
                    }
                    Some(KeyName::Escape) => {
                        cx.cancel_ime_composition();
                        cx.set_ime_focus(None);
                        *edit = Edit::default();
                        cx.request_redraw_all();
                        return true;
                    }
                    Some(KeyName::Tab) => {
                        let len = edit.inputs.len();
                        let next = (1..=len)
                            .map(|step| {
                                if key.mods.shift {
                                    (i + len - step) % len
                                } else {
                                    (i + step) % len
                                }
                            })
                            .find(|&n| edit.inputs[n].enabled);
                        edit.focus(next);
                        if let Some(n) = next {
                            edit.inputs[n].text.select_all()
                        }
                        cx.request_redraw_all();
                        return true;
                    }
                    _ => {}
                }
            }
        }
        let len = edit.inputs.len();
        for offset in 0..len {
            let i = (edit.focus.unwrap_or(0) + offset) % len;
            let e = &mut edit.inputs[i];
            if !e.enabled {
                continue;
            }
            let area = e.area(cx.scale());
            let outcome = e
                .input
                .on_event(cx, &mut e.text, area, edit.focus == Some(i), event);
            if outcome == FieldOutcome::Focus {
                if edit.focus.is_some() && edit.focus != Some(i) {
                    cx.cancel_ime_composition();
                }
                edit.focus(Some(i));
                cx.request_redraw_all();
            } else if outcome == FieldOutcome::Edited {
                if edit.page == Some(Page::Files) {
                    self.filter = e.text.text().to_owned();
                    self.scroll = 0.;
                }
                edit.notice = "";
                cx.request_redraw_all();
            }
            if outcome.taken() {
                return true;
            }
        }
        if matches!(event, Event::Press { .. }) && edit.focus.is_some() {
            cx.cancel_ime_composition();
            cx.set_ime_focus(None);
            edit.focus(None);
            cx.request_redraw_all();
        }
        edit.focus.is_some() && matches!(event, Event::Key(_) | Event::Text(_))
    }
}
