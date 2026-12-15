use super::*;
use crate::overlay::{LIMITS, LimitSpec};
use crate::settings_model::SettingsModel;

const KEY: &str = LIMITS[0].key;
const MB: u64 = 1024 * 1024;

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
