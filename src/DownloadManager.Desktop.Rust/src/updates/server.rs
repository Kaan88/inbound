//! Managed Docker notices. The active connection owns all requests; only the
//! local Host's Docker manifest can supply a missing remote latest version.
use super::{
    Face, Painter, Rect, Request, Semibold, Ui, Value, display, json, text, version, wrap,
};
use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

// Never interpolate server data into clipboard text.
const COMMANDS: [(&str, &str, &str); 2] = [
    (
        "Compose",
        "docker compose pull inbound && docker compose up -d inbound",
        "docker.compose",
    ),
    (
        "docker run",
        "docker pull ghcr.io/kaan88/inbound:latest",
        "docker.run",
    ),
];

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[derive(Default)]
struct Dismissal {
    until: Option<f64>,
    skipped: String,
}

impl Dismissal {
    fn blocks(&self, latest: &str, time: f64) -> bool {
        self.until.is_some_and(|t| t > time)
            || (!self.skipped.is_empty()
                && version(&self.skipped).is_none_or(|v| Some(v) >= version(latest)))
    }

    fn keep(&mut self, other: Self) {
        if other.until.is_some() {
            self.until = other.until;
        }
        if !other.skipped.is_empty() {
            self.skipped = other.skipped;
        }
    }
}

#[derive(Default)]
struct Dialog {
    date: String,
    // Metadata can arrive after update.notes. Keep only this dialog's release.
    raw_notes: Vec<Value>,
    lines: Vec<String>,
    expanded: bool,
    scroll: f32,
    copied: Option<(usize, bool)>,
}

#[derive(Default)]
pub struct ServerNotice {
    docker_latest: String,
    fallback: HashMap<String, Dismissal>,
    id: String,
    name: String,
    current: String,
    remote_latest: String,
    server: Dismissal,
    pending: Option<Dismissal>,
    notes_for: Option<String>,
    dialog: Option<Dialog>,
    torrents: bool,
    providers: HashSet<String>,
}

impl ServerNotice {
    /// Call on transport loss or before switching targets. An unacknowledged
    /// dismiss still applies to this saved server for this window's lifetime.
    pub fn disconnect(&mut self) {
        if let Some(pending) = self.pending.take() {
            self.fallback
                .entry(self.id.clone())
                .or_default()
                .keep(pending);
        }
        *self = Self {
            docker_latest: std::mem::take(&mut self.docker_latest),
            fallback: std::mem::take(&mut self.fallback),
            ..Self::default()
        };
    }

    pub fn ready(&mut self, id: Option<&str>, hello: &Value, snapshot: &Value) {
        self.disconnect();
        let status = &snapshot["status"];
        let Some(id) = id else {
            self.local_latest(text(status, "dockerLatestVersion"));
            return;
        };
        if id.is_empty() || hello["hostKind"] != "server" {
            return;
        }
        self.id = id.into();
        self.name = text(hello, "serverName").into();
        self.current = display(text(status, "hostVersion"));
        self.remote_latest = text(status, "latestVersion").into();
        self.server = Dismissal {
            until: crate::list::timestamp(text(status, "updateNoticeHiddenUntil")),
            skipped: text(status, "updateNoticeSkippedVersion").into(),
        };
        self.torrents = snapshot["settings"]["torrentsEnabled"] == true;
    }

    pub fn local_latest(&mut self, latest: &str) {
        if self.remote_latest.is_empty() && version(self.latest()) != version(latest) {
            self.close();
        }
        self.docker_latest = latest.trim().into();
    }

    fn latest(&self) -> &str {
        if self.remote_latest.is_empty() {
            &self.docker_latest
        } else {
            &self.remote_latest
        }
    }

    fn eligible(&self, time: f64) -> bool {
        let latest = self.latest();
        !self.id.is_empty()
            && version(&self.current)
                .zip(version(latest))
                .is_some_and(|(a, b)| a < b)
            && !self.server.blocks(latest, time)
            && self.pending.is_none()
            && !self
                .fallback
                .get(&self.id)
                .is_some_and(|d| d.blocks(latest, time))
    }

    pub fn visible(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn close(&mut self) {
        self.dialog = None;
    }

    /// Use the original request kind for correlated replies (dismiss answers
    /// host.actionResult). Pushes use their wire kind.
    pub fn reply(&mut self, kind: &str, body: &Value) {
        if self.id.is_empty() {
            return;
        }
        match kind {
            "update.latest" => {
                let old = version(self.latest());
                self.remote_latest = text(body, "latestVersion").into();
                if old != version(self.latest()) {
                    self.close();
                }
            }
            "update.notice" => {
                self.server = Dismissal {
                    until: crate::list::timestamp(text(body, "hiddenUntil")),
                    skipped: text(body, "skippedVersion").into(),
                };
                if !self.eligible(now()) {
                    self.close();
                }
            }
            "update.dismiss" => {
                if let Some(d) = self.pending.take() {
                    if body["ok"] == true {
                        self.server.keep(d);
                    } else {
                        self.fallback.entry(self.id.clone()).or_default().keep(d);
                    }
                }
            }
            "settings.changed" => {
                if let Some(enabled) = body["torrentsEnabled"].as_bool() {
                    self.torrents = enabled;
                    self.refilter();
                }
            }
            "remote.account.result" | "accounts.snapshot" => {
                let Some(accounts) = body["accounts"].as_array() else {
                    return;
                };
                if kind == "accounts.snapshot" {
                    self.providers.clear();
                }
                for a in accounts {
                    let id = text(a, "provider").to_ascii_lowercase();
                    if id.is_empty() {
                        continue;
                    }
                    if a["hasKey"] == true && a["keyUnreadable"] != true {
                        self.providers.insert(id);
                    } else {
                        self.providers.remove(&id);
                    }
                }
                self.refilter();
            }
            "update.notes" => {
                let Some(requested) = self.notes_for.take() else {
                    return;
                };
                let available = text(body, "availableVersion");
                if body["ok"] == false
                    || version(&requested) != version(self.latest())
                    || (!available.is_empty() && version(available) != version(&requested))
                {
                    return;
                }
                let Some(dialog) = &mut self.dialog else {
                    return;
                };
                dialog.date = text(body, "releaseDate").into();
                dialog.raw_notes = body["notes"].as_array().cloned().unwrap_or_default();
                self.refilter();
            }
            _ => {}
        }
    }

    fn refilter(&mut self) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.lines.clear();
        'item: for item in &dialog.raw_notes {
            let mut here = false;
            let mut other = false;
            for tag in item["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                match tag {
                    "all" | "server" | "webui" | "docker" => here = true,
                    "desktop" | "windows" | "linux" | "macos" | "extension" => other = true,
                    "torrents" if self.torrents => {}
                    provider if self.providers.contains(provider) => {}
                    _ => continue 'item,
                }
            }
            let line = text(item, "text");
            if (here || !other) && !line.is_empty() {
                dialog.lines.push(line.into());
            }
        }
    }

    pub fn action(&mut self, id: &str) -> Option<Request> {
        if id == "docker.close" {
            self.close();
            return None;
        }
        if !self.eligible(now()) {
            return None;
        }
        match id {
            "docker.how" if !self.visible() => {
                self.dialog = Some(Dialog::default());
                if self.notes_for.is_none() {
                    self.notes_for = Some(self.latest().into());
                    return Some(("update.notes".into(), json!({})));
                }
            }
            "docker.skip" | "docker.later" if self.visible() == (id == "docker.skip") => {
                let skip = self.visible();
                let latest = self.latest().to_owned();
                self.close();
                self.pending = Some(Dismissal {
                    until: (!skip).then(|| now() + 86400.),
                    skipped: if skip { latest.clone() } else { String::new() },
                });
                let action = if skip { "skip" } else { "notNow" };
                return Some((
                    "update.dismiss".into(),
                    json!({"action":action,"version":latest}),
                ));
            }
            _ => {
                let dialog = self.dialog.as_mut()?;
                match id {
                    "docker.notes" => dialog.expanded = !dialog.expanded,
                    "docker.up" => dialog.scroll = (dialog.scroll - 64.).max(0.),
                    "docker.down" => dialog.scroll += 64.,
                    _ => {
                        let i = COMMANDS.iter().position(|c| c.2 == id)?;
                        dialog.copied =
                            Some((i, mdshared_ui::platform::set_clipboard_text(COMMANDS[i].1)));
                    }
                }
            }
        }
        None
    }

    /// Draw above the list and return the height consumed, including spacing.
    pub fn banner(
        &self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) -> f32 {
        if !self.eligible(now()) {
            return 0.;
        }
        let narrow = area.w < 620.;
        let width = area.w - if narrow { 24. } else { 232. };
        let lines = wrap(
            p,
            &format!(
                "It runs {}. Pull the new image and restart the container on the Docker server.",
                self.current
            ),
            12.,
            width,
        );
        let height = 36. + 17. * lines.len() as f32 + if narrow { 38. } else { 0. };
        let r = Rect::new(area.x, area.y, area.w, height);
        let ink = if dark { [235; 3] } else { [30; 3] };
        p.rbox(r, 6., if dark { [33, 52, 68] } else { [225, 241, 255] });
        p.text(
            Semibold,
            13.,
            r.x + 12.,
            r.y + 16.,
            &format!("{} can be updated to {}", self.name, display(self.latest())),
            ink,
            width,
        );
        for (i, line) in lines.iter().enumerate() {
            p.text(
                Ui,
                12.,
                r.x + 12.,
                r.y + 35. + 17. * i as f32,
                line,
                ink,
                width,
            );
        }
        let y = if narrow {
            r.bottom() - 37.
        } else {
            r.y + height / 2. - 14.
        };
        for (x, w, label, id) in [
            (207., 116., "How to update", "docker.how"),
            (83., 74., "Not now", "docker.later"),
        ] {
            let b = Rect::new(r.right() - x, y, w, 28.);
            p.frame(
                b,
                5.,
                if dark { [53; 3] } else { [255; 3] },
                if dark { [80; 3] } else { [210; 3] },
            );
            p.text_center(Ui, 12., b, label, ink);
            hit(b, id);
        }
        height + 6.
    }

    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        let latest = display(self.latest());
        let Some(d) = &mut self.dialog else { return };
        let ink = if dark { [235; 3] } else { [30; 3] };
        let muted = if dark { [185; 3] } else { [85; 3] };
        let edge = if dark { [75; 3] } else { [213; 3] };
        let card = if dark { [52; 3] } else { [255; 3] };
        let w = (bounds.w * 0.94).min(660.);
        let inner = (w - 44.).max(1.);
        let how = wrap(
            p,
            "On the machine running Docker, pull the new image and recreate the container with the same data volume. Your downloads and settings stay there. This window reconnects automatically.",
            13.,
            inner,
        );
        let notes: Vec<_> = if d.expanded {
            d.lines
                .iter()
                .flat_map(|s| wrap(p, &format!("• {s}"), 13., inner))
                .collect()
        } else {
            Vec::new()
        };
        let content = 132.
            + 19. * (how.len() + notes.len()) as f32
            + if d.lines.is_empty() { 0. } else { 40. };
        let h = (content + 112.).min(bounds.h * 0.92);
        let r = Rect::new(
            bounds.x + (bounds.w - w) / 2.,
            bounds.y + (bounds.h - h) / 2.,
            w,
            h,
        );
        let view = Rect::new(r.x + 20., r.y + 56., inner, (h - 112.).max(0.));
        let max_scroll = (content - view.h).max(0.);
        d.scroll = d.scroll.min(max_scroll);
        p.fill_a(bounds, [0; 3], if dark { 0.54 } else { 0.28 });
        p.shadow(r, 10., dark);
        p.frame(r, 10., if dark { [44; 3] } else { [252; 3] }, edge);
        p.text(
            Semibold,
            16.,
            view.x,
            r.y + 28.,
            &format!("Update {}", self.name),
            ink,
            inner - 36.,
        );
        let close = Rect::new(view.right() - 26., r.y + 14., 28., 28.);
        p.text_center(Ui, 15., close, "×", ink);
        hit(close, "docker.close");
        let clip = p.clip(view);
        let mut body_hit = |b: Rect, id: &str| {
            let top = b.y.max(view.y);
            let bottom = b.bottom().min(view.bottom());
            if bottom > top {
                hit(Rect::new(b.x, top, b.w, bottom - top), id);
            }
        };
        let mut y = view.y - d.scroll + 14.;
        let mut heading = format!("{} → {latest}", self.current);
        if !d.date.is_empty() {
            heading.push_str(&format!(" · released {}", d.date));
        }
        p.text(Semibold, 14., view.x, y, &heading, ink, inner);
        y += 28.;
        for line in how {
            p.text(Ui, 13., view.x, y, &line, muted, inner);
            y += 19.;
        }
        y += 14.;
        for (i, (name, command, id)) in COMMANDS.iter().enumerate() {
            p.text(Ui, 12., view.x, y, name, muted, 80.);
            p.text(
                Face::Mono,
                12.,
                view.x + 84.,
                y,
                command,
                ink,
                (inner - 164.).max(1.),
            );
            let b = Rect::new(view.right() - 72., y - 14., 72., 28.);
            p.frame(b, 5., card, edge);
            let label = match d.copied {
                Some((j, true)) if j == i => "Copied",
                Some((j, false)) if j == i => "Try again",
                _ => "Copy",
            };
            p.text_center(Ui, 12., b, label, ink);
            body_hit(b, id);
            y += 36.;
        }
        if !d.lines.is_empty() {
            let b = Rect::new(view.x, y - 14., inner, 30.);
            p.frame(b, 5., card, edge);
            let arrow = if d.expanded { "▾" } else { "▸" };
            p.text(
                Semibold,
                13.,
                b.x + 10.,
                y,
                &format!("{arrow}  What changes for the server ({})", d.lines.len()),
                ink,
                inner - 20.,
            );
            body_hit(b, "docker.notes");
            y += 32.;
            for line in notes {
                p.text(Ui, 13., view.x, y, &line, ink, inner);
                y += 19.;
            }
        }
        p.restore(clip);
        for (top, label, id, enabled) in [
            (view.y, "▲", "docker.up", d.scroll > 0.),
            (
                view.bottom() - 24.,
                "▼",
                "docker.down",
                d.scroll < max_scroll,
            ),
        ] {
            if enabled {
                let b = Rect::new(view.right() + 2., top, 19., 24.);
                p.text_center(Ui, 10., b, label, ink);
                hit(b, id);
            }
        }
        p.fill(Rect::new(r.x + 1., view.bottom(), w - 2., 1.), edge);
        for (offset, width, label, id) in [
            (218., 132., "Skip this version", "docker.skip"),
            (76., 76., "Close", "docker.close"),
        ] {
            let b = Rect::new(view.right() - offset, r.bottom() - 43., width, 30.);
            if id == "docker.close" && crate::feedback::keyboard() {
                p.rbox(
                    b.inset(-2.),
                    7.,
                    if dark { [96, 205, 255] } else { [0, 95, 184] },
                );
            }
            p.frame(b, 5., card, edge);
            p.text_center(Ui, 12.5, b, label, ink);
            hit(b, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect(s: &mut ServerNotice, id: &str, latest: &str) {
        s.ready(
            Some(id),
            &json!({"hostKind":"server","serverName":"NAS"}),
            &json!({"status":{"hostVersion":"0.9.3","latestVersion":latest}}),
        );
    }

    #[test]
    fn only_docker_versions_and_connected_targets() {
        let mut s = ServerNotice::default();
        let snapshot = json!({"status":{"hostVersion":"0.9.3","latestVersion":"5.0"}});
        s.ready(None, &json!({"hostKind":"windows"}), &snapshot);
        connect(&mut s, "a", "");
        assert!(!s.eligible(now()));
        s.local_latest("0.10");
        assert!(s.eligible(now()));
        connect(&mut s, "a", "v0.9.3.0");
        assert!(!s.eligible(now()));
        s.reply("update.latest", &json!({"latestVersion":"0.10"}));
        assert!(s.eligible(now()));
        s.disconnect();
        assert!(!s.eligible(now()));
        for kind in ["windows", "linux"] {
            s.ready(Some("a"), &json!({"hostKind":kind}), &snapshot);
            assert!(!s.eligible(now()));
        }
    }

    #[test]
    fn old_host_skip_survives_switch_but_only_for_that_release_and_id() {
        let mut s = ServerNotice::default();
        connect(&mut s, "a", "0.10");
        assert!(s.action("docker.skip").is_none());
        assert_eq!(
            s.action("docker.how"),
            Some(("update.notes".into(), json!({})))
        );
        s.reply("update.notes", &json!({"ok":false}));
        assert!(s.visible());
        assert_eq!(
            s.action("docker.skip"),
            Some((
                "update.dismiss".into(),
                json!({"action":"skip","version":"0.10"})
            ))
        );
        s.reply("update.dismiss", &json!({"ok":false}));
        connect(&mut s, "b", "0.10");
        assert!(s.eligible(now()));
        connect(&mut s, "a", "v0.10.0");
        assert!(!s.eligible(now()));
        connect(&mut s, "a", "0.10.1");
        assert!(s.eligible(now()));
    }

    #[test]
    fn not_now_is_one_day_and_pushes_are_authoritative() {
        let mut s = ServerNotice::default();
        connect(&mut s, "a", "1.0");
        let before = now();
        assert_eq!(
            s.action("docker.later").unwrap().1,
            json!({"action":"notNow","version":"1.0"})
        );
        s.reply("update.dismiss", &json!({"ok":true}));
        assert!(!s.eligible(before + 86399.));
        assert!(s.eligible(now() + 86400.));
        s.reply(
            "update.notice",
            &json!({"hiddenUntil":"2030-01-01T03:00:00+03:00"}),
        );
        assert!(!s.eligible(1893455999.));
        assert!(s.eligible(1893456000.));
        s.reply("update.notice", &json!({"skippedVersion":"1.0"}));
        assert!(!s.eligible(now()));
        s.reply("update.notice", &json!({}));
        assert!(s.eligible(now()));
    }

    #[test]
    fn single_account_updates_preserve_unrelated_providers_until_a_full_snapshot() {
        let mut s = ServerNotice::default();
        connect(&mut s, "a", "1.0");
        s.reply("accounts.snapshot",&json!({"accounts":[{"provider":"one","hasKey":true},{"provider":"two","hasKey":true}]}));
        s.reply(
            "remote.account.result",
            &json!({"accounts":[{"provider":"ONE","hasKey":false}]}),
        );
        assert_eq!(s.providers, HashSet::from(["two".to_string()]));
        s.reply("accounts.snapshot", &json!({"accounts":[]}));
        assert!(s.providers.is_empty());
    }

    #[test]
    fn late_feature_changes_refilter_in_place_without_duplicates() {
        let mut s = ServerNotice::default();
        connect(&mut s, "a", "1.0");
        s.action("docker.how");
        s.reply(
            "update.notes",
            &json!({"availableVersion":"1.0","notes":[
                {"text":"shared"},
                {"text":"provider","tags":["server","torbox"]},
                {"text":"both","tags":["torrents","torbox"]},
                {"text":"torrents","tags":["torrents"]},
                {"text":"desktop","tags":["desktop","torbox"]}
            ]}),
        );
        assert_eq!(s.dialog.as_ref().unwrap().lines, ["shared"]);
        s.action("docker.notes");
        let account = json!({"accounts":[{"provider":"TorBox","hasKey":true}]});
        s.reply("remote.account.result", &account);
        assert_eq!(s.dialog.as_ref().unwrap().lines, ["shared", "provider"]);
        s.reply("settings.changed", &json!({"torrentsEnabled":true}));
        s.reply("remote.account.result", &account);
        assert_eq!(
            s.dialog.as_ref().unwrap().lines,
            ["shared", "provider", "both", "torrents"]
        );
        assert!(s.dialog.as_ref().unwrap().expanded);
        s.reply(
            "remote.account.result",
            &json!({"accounts":[
                {"provider":"torbox","hasKey":true,"keyUnreadable":true}
            ]}),
        );
        assert_eq!(s.dialog.as_ref().unwrap().lines, ["shared", "torrents"]);
        s.reply("settings.changed", &json!({"torrentsEnabled":false}));
        assert_eq!(s.dialog.as_ref().unwrap().lines, ["shared"]);
    }

    #[test]
    fn revision_and_close_discard_notes_before_late_metadata() {
        let mut s = ServerNotice::default();
        connect(&mut s, "a", "1.0.0.1");
        s.action("docker.how");
        let notes = json!({"availableVersion":"1.0.0.1","notes":[
            {"text":"old","tags":["torbox"]}
        ]});
        s.reply("update.notes", &notes);
        s.reply("update.latest", &json!({"latestVersion":"1.0.0.2"}));
        assert!(!s.visible());
        s.action("docker.how");
        s.reply("update.notes", &notes);
        s.reply(
            "remote.account.result",
            &json!({"accounts":[{"provider":"torbox","hasKey":true}]}),
        );
        assert!(s.dialog.as_ref().unwrap().lines.is_empty());
        s.action("docker.close");
        s.action("docker.how");
        s.reply(
            "update.notes",
            &json!({"availableVersion":"1.0.0.2","notes":[
                {"text":"new","tags":["torrents"]}
            ]}),
        );
        s.action("docker.close");
        s.reply("settings.changed", &json!({"torrentsEnabled":true}));
        assert!(!s.visible());
        s.action("docker.how");
        s.reply("settings.changed", &json!({"torrentsEnabled":true}));
        assert!(s.dialog.as_ref().unwrap().lines.is_empty());
    }

    #[test]
    fn notes_are_version_bound_and_cannot_supply_commands() {
        let mut s = ServerNotice::default();
        connect(&mut s, "a", "1.0");
        s.action("docker.how");
        s.reply(
            "update.notes",
            &json!({"availableVersion":"1.1","notes":[{"text":"wrong"}]}),
        );
        assert!(s.dialog.as_ref().unwrap().lines.is_empty());
        s.close();
        s.action("docker.how");
        s.reply(
            "update.notes",
            &json!({"availableVersion":"1.0","command":"other","notes":[
                {"text":"shared"},{"text":"server","tags":["docker","desktop"]},
                {"text":"elsewhere","tags":["windows"]},{"text":"off","tags":["webui","torrents"]}
            ]}),
        );
        let d = s.dialog.as_ref().unwrap();
        assert_eq!(d.lines, ["shared", "server"]);
        assert!(!d.expanded);
        assert_eq!(
            COMMANDS[0].1,
            "docker compose pull inbound && docker compose up -d inbound"
        );
        assert_eq!(COMMANDS[1].1, "docker pull ghcr.io/kaan88/inbound:latest");
        s.reply("update.latest", &json!({"latestVersion":"1.1"}));
        assert!(!s.visible());
        assert!(s.action("docker.skip").is_none());
    }
}
