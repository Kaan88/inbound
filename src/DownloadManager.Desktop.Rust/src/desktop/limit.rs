use super::*;
use crate::overlay::{LIMITS, LimitSpec};
use crate::settings_model::SettingsModel;

const KEY: &str = LIMITS[0].key;
const MB: u64 = 1024 * 1024;

pub(super) struct Meeting {
    revision: u64,
    until: Option<String>,
}

fn custom(spec: &LimitSpec, text: &str) -> Option<u64> {
    if spec.speed() {
        if !text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b','))
        {
            return None;
        }
        let mb = text.replace(',', ".").parse::<f64>().ok()?;
        return (0.1..=100_000.)
            .contains(&mb)
            .then(|| (mb * MB as f64).round_ties_even() as u64);
    }
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let count = text.parse::<u64>().ok()?;
    (1..=*spec.presets.last()?)
        .contains(&count)
        .then_some(count)
}

fn current(spec: &LimitSpec, settings: &Value) -> String {
    match settings[spec.key].as_u64() {
        None | Some(0) => String::new(),
        Some(bytes) if spec.speed() => (bytes as f64 / MB as f64).to_string(),
        Some(count) => count.to_string(),
    }
}

pub(super) fn label(settings: &Value) -> String {
    match settings[KEY].as_u64().unwrap_or(0) {
        0 => "Unlimited".into(),
        value if value % MB == 0 => format!("{} MB/s", value / MB),
        value if value % 1024 == 0 => format!("{} KB/s", value / 1024),
        value => format!("{value} B/s"),
    }
}

impl Desktop {
    pub(super) fn observe_meeting(&mut self, body: &Value) {
        if self.managed.remote() || !self.online || !self.supports("meetingLimit") {
            return;
        }
        let (Some(revision), Some(active)) = (body["revision"].as_u64(), body["enabled"].as_bool())
        else {
            return;
        };
        if self
            .meeting
            .as_ref()
            .is_some_and(|m| revision <= m.revision)
        {
            return;
        }
        let until = if active {
            let Some(stamp) = body["untilUtc"]
                .as_str()
                .filter(|s| crate::list::timestamp(s).is_some())
            else {
                return;
            };
            Some(format!("{} UTC", stamp.get(11..16).unwrap_or_default()))
        } else {
            None
        };
        self.meeting = Some(Meeting { revision, until });
    }
    pub(super) fn limit_label(&self) -> String {
        let saved = label(&self.settings);
        if self.meeting.as_ref().is_some_and(|m| m.until.is_some()) {
            let cap = match self.settings[KEY].as_u64() {
                Some(n) if n > 0 && n < 2 * MB => saved,
                _ => "2 MB/s".into(),
            };
            format!("Meeting · {cap}")
        } else {
            saved
        }
    }
    pub(super) fn meeting_command(&self) -> Option<String> {
        if !self.can_limit()
            || self.managed.remote()
            || !self.supports("meetingLimit")
            || self
                .pending
                .values()
                .any(|(kind, _)| kind == "speed.meeting")
        {
            return None;
        }
        let m = self.meeting.as_ref()?;
        Some(format!(
            "limit:meeting:{}:{}",
            m.revision,
            m.until.is_none()
        ))
    }
    pub(super) fn add_meeting_command(&mut self) {
        if let Some(id) = self.meeting_command() {
            let until = self.meeting.as_ref().and_then(|m| m.until.as_ref());
            self.overlay.add_meeting(
                id,
                until.is_some(),
                until.cloned().unwrap_or_else(|| "2 MB/s · 15 min".into()),
            );
        }
    }
    pub(super) fn can_limit(&self) -> bool {
        self.online
            && self.limit.is_none()
            && self.supports("settings")
            && self.supports("settingsCompareAndSwap")
            && self.settings["revision"].as_i64().is_some_and(|n| n >= 0)
    }
    pub(super) fn set_limit(&mut self, id: &str) {
        if !self.can_limit() {
            return;
        }
        if id.starts_with("limit:meeting:") {
            self.overlay.close();
            if self.meeting_command().as_deref() == Some(id)
                && let Some(m) = &self.meeting
            {
                let starting = m.until.is_none();
                let request = self.send(
                    "speed.meeting",
                    json!({"enabled":m.until.is_none(),"expectedRevision":m.revision}),
                    false,
                );
                self.meeting_start = if starting { request } else { None };
            }
            return;
        }
        if let Some(spec) = LIMITS.iter().find(|s| id == s.prefix) {
            // Palette and back rows share the toolbar command, not its anchor.
            let x = if self.overlay.visible() {
                None
            } else {
                self.hits
                    .iter()
                    .find(|(_, key)| key == "limit")
                    .map(|(r, _)| r.x)
            };
            self.overlay.limit(
                x,
                spec,
                &self.settings,
                &current(spec, &self.settings),
                false,
            );
            if spec.speed() {
                self.add_meeting_command();
            }
            return;
        }
        let Some((prefix, action)) = id.rsplit_once(':') else {
            return;
        };
        let Some(spec) = LIMITS.iter().find(|s| prefix == s.prefix) else {
            return;
        };
        let value = match action {
            "custom" => {
                self.overlay.limit(
                    None,
                    spec,
                    &self.settings,
                    &current(spec, &self.settings),
                    true,
                );
                return;
            }
            "apply" => {
                let Some(input) = self.overlay.limit_input(spec) else {
                    return;
                };
                let Some(value) = custom(spec, input) else {
                    self.overlay.invalid_limit();
                    return;
                };
                if self.overlay.limit_changed(&self.settings) {
                    self.overlay.close();
                    self.notice = "This limit changed on the Host. Review it and try again.".into();
                    return;
                }
                value
            }
            preset => {
                let Some(n) = preset
                    .parse::<u64>()
                    .ok()
                    .filter(|n| spec.presets.contains(n))
                else {
                    return;
                };
                if spec.speed() { n * MB } else { n }
            }
        };
        self.overlay.close();
        if self.settings[spec.key].as_u64().unwrap_or(0) == value {
            return;
        }
        let mut model = SettingsModel::default();
        model.load(
            &self.hello,
            &self.settings,
            self.managed.remote() || self.hello["hostKind"] == "server",
        );
        if !model.allowed(spec.key) {
            self.notice = "This Host does not allow limit changes.".into();
            return;
        }
        model.set(
            spec.key,
            if value == 0 {
                Value::Null
            } else {
                json!(value)
            },
        );
        match model.save() {
            Ok((kind, body)) => {
                if let Some(id) = self.send(&kind, body, false) {
                    self.limit = Some((id, model));
                }
            }
            Err(message) => self.notice = message,
        }
    }
    pub(super) fn limit_reply(&mut self, msg: &Value) -> bool {
        if !self
            .limit
            .as_ref()
            .is_some_and(|(id, _)| msg["replyTo"] == *id)
        {
            return false;
        }
        let (_, mut model) = self.limit.take().unwrap();
        let body = &msg["payload"];
        model.reply(
            if msg["type"] == "settings.result" {
                "settings.result"
            } else {
                "error"
            },
            body,
        );
        if let Some((kind, body)) = model.take_request() {
            if let Some(id) = self.send(&kind, body, false) {
                self.limit = Some((id, model));
            }
        } else if !model.error().is_empty() {
            self.notice = model.error().to_owned();
        } else if body["settings"]["revision"].as_u64() > self.settings["revision"].as_u64() {
            self.settings = body["settings"].clone();
        }
        true
    }
}

#[test]
fn meeting_commands_expire_with_the_host_revision_and_keep_stricter_limits() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["settings","settingsCompareAndSwap","meetingLimit"]}),
        snapshot: json!({"jobs":[],"settings":{"revision":1}}),
    });
    assert!(ui.meeting_command().is_none());
    ui.broadcast("speed.meetingState", json!({"revision":0,"enabled":false}));
    let start = ui.meeting_command().unwrap();
    ui.broadcast(
        "speed.meetingState",
        json!({"revision":1,"enabled":true,"untilUtc":"2026-12-15T15:45:12.1234567+00:00"}),
    );
    assert_eq!(ui.limit_label(), "Meeting · 2 MB/s");
    assert_eq!(
        crate::shell::limit_title(&ui.limit_label()),
        "Meeting · 2 MB/s"
    );
    for menu in ["palette", "limit"] {
        ui.command(menu);
        if menu == "palette" {
            ui.overlay
                .event(&mdshared_ui::host::Event::Text("meeting".into()));
        }
        let mut bitmap = mdshared_text::Bitmap::new(1440, 900);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        ui.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 1440., 900.),
        );
        assert!(
            ui.hits.iter().any(|(_, id)| id == "limit:meeting:1:false"),
            "{menu}"
        );
        ui.overlay.close();
    }
    ui.settings[KEY] = json!(MB);
    assert_eq!(ui.limit_label(), "Meeting · 1 MB/s");
    ui.broadcast("speed.meetingState", json!({"revision":0,"enabled":false}));
    assert_ne!(ui.meeting_command().unwrap(), start);
    ui.broadcast("speed.meetingState", json!({"revision":2,"enabled":false}));
    assert_eq!(ui.limit_label(), "1 MB/s");
    assert_ne!(ui.meeting_command().unwrap(), start);
}

#[test]
fn custom_limits_validate_units_and_bounds() {
    let speed = &LIMITS[0];
    assert_eq!(custom(speed, "0.1"), Some(104858));
    assert_eq!(custom(speed, "1,5"), Some(1572864));
    assert_eq!(custom(speed, "100000"), Some(100000 * MB));
    for bad in ["", "0", "0.09", "1.2.3", "NaN", "1e3", "100000.1"] {
        assert_eq!(custom(speed, bad), None);
    }
    for (spec, max) in LIMITS[1..].iter().zip([16, 64, 32]) {
        assert_eq!(custom(spec, &max.to_string()), Some(max));
        assert_eq!(custom(spec, &(max + 1).to_string()), None);
        assert_eq!(custom(spec, "0"), None);
        assert_eq!(custom(spec, "1.5"), None);
    }
}

#[test]
fn compact_palette_opens_limits_without_toolbar_hits() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["settings", "settingsCompareAndSwap"]}),
        snapshot: json!({"jobs":[],"settings":{"revision":17,"defaultConnections":8}}),
    });
    ui.command("palette");
    assert!(ui.hits.is_empty());
    ui.command("limit");
    assert_eq!(ui.overlay.focused(), "limit:0");
    ui.command("limit:download");
    assert_eq!(ui.overlay.focused(), "limit:download:8");
}

#[test]
fn limit_editor_rejects_invalid_input_and_concurrent_changes() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["settings", "settingsCompareAndSwap"]}),
        snapshot: json!({"jobs":[],"settings":{"revision":17,"maxConnectionsPerHost":7}}),
    });
    ui.command("limit:server");
    assert_eq!(ui.overlay.focused(), "limit:server:custom");
    ui.command("limit:server:custom");
    ui.overlay
        .event(&mdshared_ui::host::Event::Text("65".into()));
    ui.command("limit:server:apply");
    assert!(ui.overlay.visible());
    ui.overlay
        .event(&mdshared_ui::host::Event::Text("9".into()));
    ui.settings["maxConnectionsPerHost"] = json!(12);
    ui.command("limit:server:apply");
    assert!(!ui.overlay.visible());
    assert!(ui.notice.contains("changed on the Host"));
    assert_eq!(ui.settings["maxConnectionsPerHost"], 12);
}

#[test]
fn limit_menu_reflects_custom_settings_and_requires_conditional_writes() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready{hello:json!({"capabilities":["settings"]}),snapshot:json!({"jobs":[],"settings":{"revision":17,"globalSpeedLimitBytesPerSecond":512000}})});
    assert_eq!(label(&ui.settings), "500 KB/s");
    ui.command("limit");
    assert!(!ui.overlay.visible());
    ui.hello["capabilities"] = json!(["settings", "settingsCompareAndSwap"]);
    ui.settings[KEY] = json!(25 * MB);
    ui.command("limit");
    assert_eq!(ui.overlay.focused(), "limit:25");
    ui.command("limit:10");
    assert_eq!(
        label(&ui.settings),
        "25 MB/s",
        "no optimistic update when disconnected"
    );
}
