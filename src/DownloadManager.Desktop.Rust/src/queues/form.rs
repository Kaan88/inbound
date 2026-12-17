use super::*;

pub(super) struct Editor {
    key: &'static str,
    field: FramedField,
    input: FieldInput,
    pub bounds: Rect,
}

fn integer(v: &Value, min: i64, max: i64) -> Option<i64> {
    let n = v.as_i64().or_else(|| text(v).trim().parse().ok())?;
    (min..=max).contains(&n).then_some(n)
}
fn valid_name(v: &Value) -> bool {
    (1..=80).contains(&text(v).trim().encode_utf16().count())
}
pub(super) fn policy(q: &mut Value) -> Result<(), &'static str> {
    policy_fields(q, true)
}
fn policy_fields(q: &mut Value, check_name: bool) -> Result<(), &'static str> {
    if check_name {
        if !valid_name(&q["name"]) {
            return Err("Enter a queue name (1–80 characters).");
        }
        q["name"] = json!(text(&q["name"]).trim());
    }
    q["maxConcurrentDownloads"] =
        json!(integer(&q["maxConcurrentDownloads"], 1, 16).ok_or("Concurrent files: 1–16.")?);
    if q["quotaBytes"].is_string() {
        let mb = text(&q["quotaBytes"])
            .trim()
            .parse::<f64>()
            .unwrap_or_default();
        if !(1.0 / 1048576.0..=10485760.).contains(&mb) {
            return Err("Quota: positive MB, up to 10,485,760.");
        }
        q["quotaBytes"] = json!((mb * 1048576.).round() as i64);
    } else if q["quotaEnabled"] == true
        && !q["quotaBytes"]
            .as_i64()
            .is_some_and(|b| (1..=10_485_760_i64 * 1_048_576).contains(&b))
    {
        return Err("Quota: positive MB, up to 10,485,760.");
    }
    q["quotaWindowHours"] =
        json!(integer(&q["quotaWindowHours"], 1, 8760).ok_or("Quota hours: 1–8,760.")?);
    if !q["retryLimit"].is_null() {
        q["retryLimit"] = json!(integer(&q["retryLimit"], 0, 100).ok_or("Retry limit: 0–100.")?);
    }
    Ok(())
}
pub(super) fn minutes(v: &Value) -> Option<u32> {
    let t = text(v).trim();
    if t.len() != 5
        || !t.is_ascii()
        || t.as_bytes()[2] != b':'
        || !t
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 2 || b.is_ascii_digit())
    {
        return None;
    }
    let h = t[..2].parse::<u32>().ok()?;
    let m = t[3..].parse::<u32>().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}
fn date(s: &str) -> bool {
    if s.len() != 10
        || !s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let y = s[..4].parse::<u32>().unwrap_or_default();
    let m = s[5..7].parse::<u32>().unwrap_or_default();
    let d = s[8..].parse::<u32>().unwrap_or_default();
    let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    y > 0
        && d > 0
        && d <= match m {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        }
}
pub(super) fn normalize(settings: &mut Value, saved: &Value) -> Result<(), &'static str> {
    let allow_system = settings["allowSystemCompletionActions"] == true;
    for (i, q) in settings["queues"]
        .as_array_mut()
        .ok_or("Missing queues.")?
        .iter_mut()
        .enumerate()
    {
        if *q != saved["queues"][i] {
            policy_fields(q, false)?;
        }
    }
    let Some(schedules) = settings["schedules"].as_array_mut() else {
        return Ok(());
    };
    for s in schedules {
        if s["timedStartEnabled"] == false && !s["repeatEveryMinutes"].is_null() {
            return Err("Periodic synchronization requires timed start.");
        }
        if list(&saved["schedules"]).contains(s) {
            continue;
        }
        let old = list(&saved["schedules"])
            .iter()
            .find(|old| old["id"] == s["id"]);
        if !allow_system
            && ["exitWhenDone", "shutdownWhenDone"]
                .iter()
                .any(|&key| s[key] == true && old.is_none_or(|previous| previous[key] != true))
        {
            return Err("Allow computer actions before enabling exit or shutdown.");
        }
        if !valid_name(&s["name"]) {
            return Err("Schedule name: 1–80 characters.");
        }
        for key in ["name", "startTime", "stopTime", "startDate"] {
            let val = text(&s[key]).trim();
            s[key] = if val.is_empty() {
                Value::Null
            } else {
                json!(val)
            };
        }
        if minutes(&s["startTime"]).is_none()
            || (!s["stopTime"].is_null() && minutes(&s["stopTime"]).is_none())
        {
            return Err("Use HH:mm for schedule times.");
        }
        if !s["startDate"].is_null() && !date(text(&s["startDate"])) {
            return Err("Use a valid date: YYYY-MM-DD.");
        }
        s["kind"] = json!(if s["startDate"].is_null() {
            "daily"
        } else {
            "oneTime"
        });
        if s["startDate"].is_null()
            && text(&s["days"]).trim().is_empty()
            && old.is_none_or(|previous| {
                !previous["startDate"].is_null() || previous["kind"] != "daily"
            })
        {
            s["days"] = json!(DAYS.join(","));
        }
        if s["startOnHostStartup"] != true && s["timedStartEnabled"] == false {
            return Err("Choose startup or a timed start.");
        }
        if !s["repeatEveryMinutes"].is_null() {
            s["repeatEveryMinutes"] = json!(
                integer(&s["repeatEveryMinutes"], 1, 1440)
                    .ok_or("Check interval: 1–1,440 minutes.")?
            );
        }
    }
    Ok(())
}
impl Queues {
    pub(super) fn schedule_action(&mut self, verb: &str, arg: &str) {
        let queue = self.q()["id"].clone();
        if verb == "newSchedule" {
            if self.draft["schedules"].is_null() {
                self.draft["schedules"] = json!([]);
            }
            let Some(rows) = self.draft["schedules"].as_array_mut() else {
                return;
            };
            self.schedule = Some(rows.len());
            rows.push(json!({"id":Uuid::new_v4().to_string(),"queueId":queue,"name":"Daily","startTime":"09:00","enabled":true,"timedStartEnabled":true,"shutdownMode":"shutdown","days":DAYS.join(",")}));
            self.reset_view();
            return;
        }
        let Some(i) = self.schedule else { return };
        let n = self.queues().len();
        let system = self.completion_actions();
        let sites = self.has("sites");
        if self.trigger_locked(&self.schedules()[i])
            && !matches!(verb, "cycle" | "removeSchedule" | "retry")
            && !(verb == "check" && arg == "siteTransfers")
        {
            self.notice = "Edit this schedule’s completion actions and timing on its PC.".into();
            return;
        }
        match verb {
            "cycle" => {
                let len = self.schedules().len();
                self.schedule = (1..=len)
                    .map(|k| (i + k) % len)
                    .find(|k| self.schedules()[*k]["queueId"] == queue);
            }
            "removeSchedule" => {
                self.draft["schedules"].as_array_mut().unwrap().remove(i);
                self.select(self.selected);
            }
            "target" => {
                let next = (self.selected + 1) % n;
                self.draft["schedules"][i]["queueId"] = self.queues()[next]["id"].clone();
                self.select(next);
                self.schedule = Some(i);
            }
            "retry" => {
                let omitted = self.saved["queues"][self.selected]
                    .as_object()
                    .is_some_and(|o| !o.contains_key("retryLimit"));
                let q = &mut self.draft["queues"][self.selected];
                if q["retryLimit"].is_null() {
                    q["retryLimit"] = json!(3);
                } else if omitted {
                    if let Some(obj) = q.as_object_mut() {
                        obj.remove("retryLimit");
                    }
                } else {
                    q["retryLimit"] = Value::Null;
                }
            }
            "allow" if system && self.has("programSettings") => {
                self.draft["allowSystemCompletionActions"] =
                    json!(self.draft["allowSystemCompletionActions"] != true);
            }
            _ => {
                let saved_schedule = list(&self.saved["schedules"])
                    .iter()
                    .find(|old| old["id"] == self.draft["schedules"][i]["id"])
                    .cloned();
                let s = &mut self.draft["schedules"][i];
                match verb {
                    "check"
                        if matches!(
                            arg,
                            "enabled" | "startOnHostStartup" | "timedStartEnabled"
                        ) || system
                            && matches!(
                                arg,
                                "openFileWhenDone" | "exitWhenDone" | "shutdownWhenDone"
                            )
                            || system
                                && arg == "forceShutdown"
                                && self.completion_host.supports_force(s)
                                && s["shutdownWhenDone"] == true
                            || sites && arg == "siteTransfers" =>
                    {
                        s[arg] = json!(if arg == "timedStartEnabled" {
                            s[arg] == false
                        } else {
                            s[arg] != true
                        })
                    }
                    "mode" if system && s["shutdownWhenDone"] == true => {
                        let mode = text(&s["shutdownMode"]).to_ascii_lowercase();
                        s["shutdownMode"] = json!(match mode.as_str() {
                            "restart" => "logoff",
                            "logoff" => "shutdown",
                            _ => "restart",
                        })
                    }
                    "repeat"
                        if s["timedStartEnabled"] != false
                            || !s["repeatEveryMinutes"].is_null() =>
                    {
                        if s["repeatEveryMinutes"].is_null() {
                            s["repeatEveryMinutes"] = json!(60);
                        } else if saved_schedule
                            .as_ref()
                            .and_then(Value::as_object)
                            .is_some_and(|o| !o.contains_key("repeatEveryMinutes"))
                        {
                            if let Some(obj) = s.as_object_mut() {
                                obj.remove("repeatEveryMinutes");
                            }
                        } else {
                            s["repeatEveryMinutes"] = Value::Null;
                        }
                    }
                    "clearStop" => {
                        if saved_schedule
                            .as_ref()
                            .and_then(Value::as_object)
                            .is_some_and(|o| !o.contains_key("stopTime"))
                        {
                            if let Some(obj) = s.as_object_mut() {
                                obj.remove("stopTime");
                            }
                        } else {
                            s["stopTime"] = Value::Null;
                        }
                    }
                    "every" => s["days"] = json!(DAYS.join(",")),
                    "day" if DAYS.contains(&arg) => {
                        let days = DAYS
                            .into_iter()
                            .filter(|d| {
                                text(&s["days"]).split(',').any(|v| v.trim() == *d) ^ (*d == arg)
                            })
                            .collect::<Vec<_>>();
                        if !days.is_empty() {
                            s["days"] = json!(days.join(","));
                        }
                    }
                    _ => return,
                }
            }
        }
        let offset = self.scroll;
        self.reset_view();
        if !matches!(verb, "removeSchedule" | "cycle" | "target") {
            self.scroll = offset;
        }
    }
    fn owner(&mut self, key: &str) -> &mut Value {
        if self.page == Page::Edit {
            &mut self.editor
        } else if self.tab == Tab::Limits || key == "retryLimit" {
            &mut self.draft["queues"][self.selected]
        } else {
            &mut self.draft["schedules"][self.schedule.unwrap()]
        }
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        for e in &mut self.fields {
            e.field.on_timer(cx, &mut e.input, e.bounds, name);
        }
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if self.discard || self.page == Page::Delete {
            match event {
                Event::Key(_) | Event::Text(_) => return true,
                Event::Press { .. } => self.confirmation_focus = Default::default(),
                _ => {}
            }
        }
        if !self.visible() || self.pending.is_some() || self.discard || self.continuing {
            return false;
        }
        if !self.fields.iter().any(|e| e.input.menu_open()) {
            if self
                .scroll_bar
                .event(event, &mut self.scroll, self.max_scroll, self.scroll_page)
            {
                cx.request_redraw_all();
                return true;
            }
            if let Event::Wheel { dy, .. } = event {
                self.scroll = (self.scroll - dy).clamp(0., self.max_scroll);
                cx.request_redraw_all();
                return true;
            }
            if let Event::Key(k) = event
                && k.name == Some(KeyName::Tab)
                && !self.fields.is_empty()
            {
                let n = self.fields.len();
                let start = self.focus.unwrap_or(if k.mods.shift { 0 } else { n - 1 });
                let Some(next) = (1..=n)
                    .map(|d| {
                        if k.mods.shift {
                            (start + n - d) % n
                        } else {
                            (start + d) % n
                        }
                    })
                    .find(|i| self.fields[*i].bounds.w > 0.)
                else {
                    return false;
                };
                cx.cancel_ime_composition();
                self.focus = Some(next);
                cx.request_redraw_all();
                return true;
            }
        }
        cx.set_ime_focus(self.anchor);
        let focus = self.focus;
        for i in focus
            .into_iter()
            .chain((0..self.fields.len()).filter(|i| Some(*i) != focus))
        {
            let e = &mut self.fields[i];
            if e.bounds.w <= 0. {
                continue;
            }
            let out = e
                .input
                .framed_event(cx, &mut e.field, e.bounds, focus == Some(i), event);
            if out == FieldOutcome::Edited {
                let (key, val) = (e.key, e.field.text().to_owned());
                self.owner(key)[key] = json!(val);
                self.notice.clear();
                cx.request_redraw_all();
            } else if out == FieldOutcome::Focus {
                self.focus = Some(i);
                cx.request_redraw_all();
            }
            if out.taken() {
                return true;
            }
        }
        false
    }
    pub(super) fn input(
        &mut self,
        p: &mut Painter<'_>,
        pal: &Palette,
        key: &'static str,
        r: Rect,
        editable: bool,
    ) {
        let i = self
            .fields
            .iter()
            .position(|e| e.key == key)
            .unwrap_or_else(|| {
                let val = &self.owner(key)[key];
                let initial = if key == "quotaBytes" && val.is_number() {
                    (number(val) as f64 / 1048576.).to_string()
                } else if val.is_number() {
                    val.to_string()
                } else {
                    text(val).to_owned()
                };
                let mut field = FramedField::new().with_undo();
                field.set_escape_clears(false);
                field.field_mut().set_text(&initial);
                self.fields.push(Editor {
                    key,
                    field,
                    input: FieldInput::new(),
                    bounds: r,
                });
                self.fields.len() - 1
            });
        let e = &mut self.fields[i];
        e.bounds = if editable { r } else { Rect::default() };
        let focused = editable && self.focus == Some(i);
        field::draw_frame(
            p,
            pal,
            r,
            field::FrameStyle::Toolkit,
            field::FrameState {
                focused,
                disabled: !editable,
                ..Default::default()
            },
        );
        if let Some(clear) = e.field.clear_rect(r)
            && editable
        {
            p.text_center(Face::Ui, 15., clear, "×", pal.muted);
        }
        let rect = e.field.text_rect(r);
        let face = e.field.face();
        let caret = e.field.field_mut().draw_with_caret(
            p,
            rect,
            face,
            field::TEXT,
            &FieldColors {
                text: pal.text,
                placeholder: pal.muted,
                selection: pal.selection,
                caret: pal.text,
            },
            if key == "startDate" {
                "Repeat on the days above"
            } else {
                ""
            },
            focused,
            true,
        );
        if focused {
            self.anchor = Some(caret);
        }
    }
    pub(super) fn menu(&mut self, p: &mut Painter<'_>, pal: &Palette, bounds: Rect) {
        if let Some(e) = self.focus.and_then(|i| self.fields.get_mut(i)) {
            e.input.draw_menu(p, pal, bounds);
        }
    }
}

#[test]
fn startup_only_allows_clearing_but_not_enabling_periodic_checks() {
    let mut q = Queues {
        draft: json!({"queues":[{"id":1}], "schedules":[{
            "name":"Morning", "startTime":"09:00", "startOnHostStartup":true,
            "repeatEveryMinutes":"45"
        }]}),
        schedule: Some(0),
        ..Default::default()
    };
    let saved = q.draft.clone();
    q.schedule_action("check", "timedStartEnabled");
    assert_eq!(q.schedules()[0]["repeatEveryMinutes"], "45");
    assert_eq!(
        normalize(&mut q.draft.clone(), &saved),
        Err("Periodic synchronization requires timed start.")
    );
    q.schedule_action("check", "timedStartEnabled");
    normalize(&mut q.draft, &saved).unwrap();
    assert_eq!(q.schedules()[0]["repeatEveryMinutes"], 45);
    q.schedule_action("check", "timedStartEnabled");
    q.schedule_action("repeat", "");
    normalize(&mut q.draft, &saved).unwrap();
    assert!(q.schedules()[0]["repeatEveryMinutes"].is_null());
    q.schedule_action("repeat", "");
    assert!(q.schedules()[0]["repeatEveryMinutes"].is_null());
}
