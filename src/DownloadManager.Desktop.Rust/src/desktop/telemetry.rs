use super::*;
use std::time::{Duration, Instant};

pub(super) const TIMER: &str = "inspector.refresh";

// Inspector history_window uses at most the last 60 download points, with
// uploads indexed relative to the download array (not the upload tail).
fn same_visible_history(body: &Value, old: &Value) -> bool {
    if body["jobId"] != old["jobId"] || body["intervalSeconds"] != old["intervalSeconds"] {
        return false;
    }
    let (Some(a), Some(b)) = (
        body["bytesPerSecond"].as_array(),
        old["bytesPerSecond"].as_array(),
    ) else {
        return false;
    };
    let start = a.len().saturating_sub(60);
    a.len() == b.len()
        && a[start..] == b[start..]
        && (start..a.len())
            .all(|i| body["uploadBytesPerSecond"].get(i) == old["uploadBytesPerSecond"].get(i))
}

#[derive(Default)]
pub(super) struct Telemetry {
    renew: Option<Instant>,
    refused: bool,
    shown: Option<Target>,
    deadline: Option<Instant>,
    // A target change may be observed by a reply before the next paint.
    initial: bool,
    blocked: HashMap<&'static str, String>,
}

#[derive(PartialEq, Eq)]
struct Target {
    job: String,
    live: &'static [&'static str],
    once: &'static [&'static str],
    running: bool,
    watch: bool,
}

impl Telemetry {
    // A watch belongs to the connection, not the selection or tab.
    pub(super) fn reset_target(&mut self) {
        self.shown = None;
        self.deadline = None;
        self.initial = false;
        self.blocked.clear();
    }

    fn next_tick(&self) -> Option<Instant> {
        self.deadline.into_iter().chain(self.renew).min()
    }

    fn watch_request(&mut self, now: Instant, supported: bool) -> Option<Value> {
        let on = supported && !self.refused && self.shown.as_ref().is_some_and(|t| t.watch);
        if on {
            if self.renew.is_some_and(|at| now < at) {
                return None;
            }
            self.renew = Some(now + Duration::from_secs(45));
        } else {
            self.renew.take()?;
        }
        Some(json!({"on":on,"leaseSeconds":60}))
    }

    // Draws (including those caused by replies) must neither poll nor postpone a tick.
    fn due(&mut self, now: Instant) -> bool {
        if !self.initial && self.deadline.is_none_or(|at| now < at) {
            return false;
        }
        let Some(shown) = &self.shown else {
            return false;
        };
        if shown.running && !shown.live.is_empty() {
            self.deadline = Some(now + Duration::from_secs(1));
        }
        true
    }
}

impl Desktop {
    // These reads don't affect controls outside the Inspector. A new start
    // timestamp alone doesn't move its relative, right-aligned speed plot.
    // Always apply the reply so the request drains and the clock stays current.
    #[cfg(test)]
    fn unchanged_inspector_read(&self, update: &Update) -> bool {
        self.inspector_frame(update) == damage::Frame::Unchanged
    }

    pub(super) fn inspector_frame(&self, update: &Update) -> damage::Frame {
        use damage::Frame;
        let Update::Reply(msg) = update else {
            return Frame::Full;
        };
        let Some((kind, Some(job))) = msg["replyTo"].as_str().and_then(|id| self.pending.get(id))
        else {
            return Frame::Full;
        };
        if !self.online
            || !self.shell_input()
            || self.detail_id() != Some(job.as_str())
            || self.list.package.is_some()
            || self.pane.w <= 0.
            || !self.notice.is_empty()
        {
            return Frame::Full;
        }
        // The next draw schedules a replacement for a blocked final read,
        // even when a completed job has no periodic refresh deadline.
        if !self.telemetry.blocked.is_empty() || self.telemetry.shown != self.telemetry_target() {
            return Frame::Full;
        }
        let body = &msg["payload"];
        let unchanged = match (kind.as_str(), msg["type"].as_str()) {
            ("job.segments", Some("job.segmentsResult")) => {
                body.is_array() && body == &self.inspector.segments
            }
            ("job.connections", Some("job.connectionsResult")) => {
                body.is_array() && body == &self.inspector.connections
            }
            ("speed.history", Some("speed.historyResult")) => {
                let old = &self.inspector.history;
                if body["jobId"] != *job
                    || !body["bytesPerSecond"].is_array()
                    || body["ok"] == false
                {
                    return Frame::Full;
                }
                if !same_visible_history(body, old) {
                    // History only paints inside the fixed-height overview card.
                    // Use the last visible slice; a target change, scrolling or
                    // resizing also queues its own full repaint.
                    let rect = self
                        .inspector
                        .history_card
                        .as_ref()
                        .filter(|(id, _)| id == job && self.inspector.tab == 0)
                        .map_or(self.pane, |(_, card)| *card);
                    return Frame::Region(rect.inset(-2.));
                }
                true
            }
            _ => false,
        };
        if unchanged {
            Frame::Unchanged
        } else {
            Frame::Full
        }
    }

    fn telemetry_target(&self) -> Option<Target> {
        if !self.online || !self.inspector_editable() || self.pane.h <= 0. {
            return None;
        }
        if let Some(package) = &self.list.package {
            // Match package_body: never substitute one member for concurrent transfers.
            let group = self.list.groups.iter().find(|g| g["id"] == *package)?;
            let mut single = None;
            for id in group["jobIds"].as_array()? {
                let child = self.jobs.iter().find(|j| j["id"] == *id)?;
                if child["state"] != "completed" {
                    if single.is_some() || child["state"] != "downloading" {
                        return None;
                    }
                    single = id.as_str();
                }
            }
            return Some(Target {
                job: single?.to_owned(),
                live: &["speed.history"],
                once: &[],
                running: true,
                watch: false,
            });
        }
        let id = self.list.focus.as_deref()?;
        let job = self.jobs.iter().find(|j| j["id"] == id)?;
        let torrent = &job["torrent"];
        let running = matches!(
            job["state"].as_str(),
            Some("connecting" | "downloading" | "verifying")
        ) || torrent["seeding"] == true
            || torrent["checking"] == true
            || torrent["repairing"] == true;
        let (live, once): (&[&str], &[&str]) = match (torrent.is_object(), self.inspector.tab) {
            (false, 0) if job["activeConnections"].is_u64() => {
                (&["speed.history", "job.segments"], &[])
            }
            (false, 0) => (&["speed.history", "job.segments", "job.connections"], &[]),
            (false, 1) => (&["job.connections"], &[]),
            (true, 0) => (&["speed.history", "torrent.pieces"], &["torrent.details"]),
            (true, 1) => (&["torrent.files"], &[]),
            (true, 2) => (&["torrent.peers"], &[]),
            (true, 3) => (&["torrent.trackers"], &[]),
            (true, 4) => (&["torrent.pieces"], &[]),
            (true, 5) => (&[], &["torrent.options"]),
            _ => return None,
        };
        Some(Target {
            job: id.to_owned(),
            live,
            once,
            running: running && !live.is_empty(),
            watch: running && torrent.is_object(),
        })
    }

    fn telemetry_pending(&self, kind: &str, job: &str) -> bool {
        self.pending
            .values()
            .any(|(k, id)| k == kind && id.as_deref() == Some(job))
    }

    fn sync_telemetry(&mut self) {
        let target = self.telemetry_target();
        if self.telemetry.shown == target {
            return;
        }
        self.telemetry.reset_target();
        self.telemetry.initial = target.is_some();
        self.telemetry.shown = target;
        let Some(shown) = &self.telemetry.shown else {
            return;
        };
        for &kind in shown.live.iter().chain(shown.once) {
            if let Some((request, _)) = self
                .pending
                .iter()
                .find(|(_, (k, id))| k == kind && id.as_deref() == Some(shown.job.as_str()))
            {
                self.telemetry.blocked.insert(kind, request.clone());
            }
        }
    }

    // Observe any target transition while replyTo is still in pending, before
    // either file consumer sees it. Even a stale error drains the old request.
    pub(super) fn take_pending_reply(&mut self, request: &str) -> Option<(String, Option<String>)> {
        let stale = self.stale_telemetry(request);
        self.pending.remove(request).filter(|_| !stale)
    }

    fn stale_telemetry(&mut self, request: &str) -> bool {
        let Some((kind, Some(_))) = self.pending.get(request) else {
            return false;
        };
        if !Self::telemetry_kind(kind) {
            return false;
        }
        self.sync_telemetry();
        if !self.telemetry.blocked.values().any(|id| id == request) {
            return false;
        }
        if let Some(read) = self.file_reads.get_mut(request) {
            // Files is the only read on this tab. The edit invalidation path
            // drains both consumers and issues the replacement itself.
            read.edited = true;
            self.telemetry.blocked.remove("torrent.files");
            if self.telemetry.shown.as_ref().is_some_and(|t| !t.running) {
                self.telemetry.initial = false;
            }
            return false;
        }
        true
    }

    fn telemetry_reads(&mut self, now: Instant) -> Vec<&'static str> {
        self.sync_telemetry();
        let due = self.telemetry.due(now);
        let initial = std::mem::take(&mut self.telemetry.initial);
        let Some(shown) = &self.telemetry.shown else {
            return vec![];
        };
        let mut reads = Vec::new();
        for &kind in shown.live.iter().chain(shown.once) {
            if let Some(request) = self.telemetry.blocked.get(kind) {
                if self.pending.contains_key(request) {
                    continue;
                }
                self.telemetry.blocked.remove(kind);
            } else if !initial && !(due && shown.live.contains(&kind)) {
                continue;
            }
            if kind == "torrent.files" || !self.telemetry_pending(kind, &shown.job) {
                reads.push(kind);
            }
        }
        reads
    }

    fn sync_watch(&mut self, now: Instant) {
        let supported = self.supports("torrents");
        if let Some(payload) = self.telemetry.watch_request(now, supported) {
            self.send("torrent.watch", payload, false);
        }
    }

    pub(super) fn hide_telemetry(&mut self) {
        self.telemetry.reset_target();
        if self.online && self.client.is_some() {
            self.sync_watch(Instant::now());
        } else {
            self.telemetry = Telemetry::default();
        }
    }

    pub(super) fn refresh_telemetry(&mut self, cx: &mut Cx<'_, Update>) {
        if self.client.is_none() || !self.online {
            self.telemetry = Telemetry::default();
            return;
        }
        if cx.hidden() || cx.window().is_minimized() == Some(true) {
            self.hide_telemetry();
            return;
        }
        let previous = self.telemetry.next_tick();
        let now = Instant::now();
        let reads = self.telemetry_reads(now);
        self.sync_watch(now);
        for kind in reads {
            let job = self.telemetry.shown.as_ref().unwrap().job.clone();
            if kind == "torrent.files" {
                // Join inline reads; respect outstanding edits and reopened rows.
                self.request_files(&job, false);
            } else {
                self.send(kind, json!({"jobId":job}), false);
            }
        }
        if let Some(at) = self.telemetry.next_tick()
            && previous != Some(at)
        {
            cx.timer_at(TIMER, at);
        }
    }

    pub(super) fn telemetry_kind(kind: &str) -> bool {
        matches!(
            kind,
            "speed.history"
                | "job.connections"
                | "job.segments"
                | "torrent.details"
                | "torrent.files"
                | "torrent.peers"
                | "torrent.trackers"
                | "torrent.pieces"
                | "torrent.options"
        )
    }

    // Called after replyTo lookup, shared file reads and inspector writes
    // (setOptions shares optionsResult with the read).
    pub(super) fn telemetry_reply(
        &mut self,
        kind: &str,
        job: Option<&str>,
        msg: &mut Value,
    ) -> bool {
        let result = msg["type"].as_str().unwrap_or_default();
        if kind == "torrent.watch" {
            if result != "torrent.actionResult"
                && msg["payload"]["message"].as_str().is_some_and(|s| {
                    s.trim_start()
                        .to_ascii_lowercase()
                        .starts_with("unknown message type")
                })
            {
                self.telemetry.refused = true;
                self.telemetry.renew = None;
            }
            return true;
        }
        let request = result.strip_suffix("Result").unwrap_or_default();
        if !Self::telemetry_kind(request) {
            return Self::telemetry_kind(kind) && !matches!(result, "error" | "protocol.error");
        }
        if request != kind || !self.online {
            return true;
        }
        let body = &mut msg["payload"];
        if kind == "speed.history" && job.is_none() {
            return !body["jobId"].is_null();
        }
        let Some(id) = job else { return true };
        if (kind == "speed.history" || !body["jobId"].is_null()) && body["jobId"] != id {
            return true;
        }
        if kind == "torrent.options"
            && !body["options"]["jobId"].is_null()
            && body["options"]["jobId"] != id
        {
            return true;
        }
        if kind == "torrent.files" {
            return self.list.package.is_some() || self.detail_id() != Some(id);
        }
        let Some(target) = self.telemetry_target() else {
            return true;
        };
        if target.job != id || !(target.live.contains(&kind) || target.once.contains(&kind)) {
            return true;
        }
        if kind == "speed.history" && body["ok"] != false {
            self.inspector.history = body.take();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui(job: Value) -> Desktop {
        let mut ui = Desktop {
            online: true,
            jobs: vec![job],
            pane: Rect::new(0., 0., 420., 600.),
            ..Default::default()
        };
        ui.list.focus = Some("a".into());
        ui
    }

    #[test]
    fn clipped_inspector_history_matches_full_paint() {
        for scale in [1., 1.5] {
            let mut ui = Desktop::default();
            ui.apply(Update::Ready {
                hello: json!({}),
                snapshot: json!({"jobs":[{"id":"a","state":"downloading","fileName":"test.zip","totalBytes":100}],"settings":{}}),
            });
            ui.select("a");
            let bounds = Rect::new(0., 0., 1300., 800.);
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let mut image =
                mdshared_text::Bitmap::new((1300. * scale) as u32, (800. * scale) as u32);
            ui.draw(&mut Painter::new(&mut image, &mut gfx, scale), bounds);
            ui.telemetry_reads(Instant::now());
            ui.pending
                .insert("h".into(), ("speed.history".into(), Some("a".into())));
            let update = Update::Reply(json!({"type":"speed.historyResult","replyTo":"h",
                "payload":{"jobId":"a","intervalSeconds":1,"bytesPerSecond":[1,1500,0,3400,2]}}));
            let damage::Frame::Region(r) = ui.frame_plan(&update) else {
                panic!("expected history damage")
            };
            assert!(r.h < ui.pane.h / 2.);
            let before = image.pixels.clone();
            ui.apply(update);
            let mut p = Painter::new(&mut image, &mut gfx, scale);
            p.clip(r);
            ui.draw(&mut p, bounds);
            assert!(before != image.pixels);
            let hits = ui.hits.clone();
            let mut full = mdshared_text::Bitmap::new(image.width, image.height);
            ui.draw(&mut Painter::new(&mut full, &mut gfx, scale), bounds);
            assert!(full.pixels == image.pixels);
            assert_eq!(hits, ui.hits);
        }
    }

    #[test]
    fn only_unchanged_correlated_inspector_samples_skip_paint() {
        let mut ui = ui(json!({"id":"a","state":"downloading"}));
        ui.telemetry_reads(Instant::now());
        ui.pending
            .insert("h".into(), ("speed.history".into(), Some("a".into())));
        ui.inspector.history = json!({"jobId":"a","start":"old","bytesPerSecond":[7]});
        let history = |n| {
            Update::Reply(json!({"type":"speed.historyResult","replyTo":"h",
            "payload":{"jobId":"a","start":"new","bytesPerSecond":[n]}}))
        };
        assert!(ui.unchanged_inspector_read(&history(7)));
        assert_eq!(
            ui.frame_plan(&Update::Scoped(ui.managed.epoch, Box::new(history(7)))),
            super::damage::Frame::Unchanged
        );
        assert!(!ui.unchanged_inspector_read(&history(8)));
        assert_eq!(
            ui.frame_plan(&history(8)),
            damage::Frame::Region(ui.pane.inset(-2.))
        );
        let long = |prefix, tail| {
            let mut down = vec![7; 61];
            down[0] = prefix;
            down[60] = tail;
            json!({"jobId":"a","bytesPerSecond":down})
        };
        assert!(same_visible_history(&long(1, 7), &long(2, 7)));
        assert!(!same_visible_history(&long(1, 7), &long(1, 9)));
        ui.apply(history(7));
        assert_eq!(ui.inspector.history["start"], "new");
        assert!(!ui.unchanged_inspector_read(&history(7)));
        ui.pending
            .insert("s".into(), ("job.segments".into(), Some("a".into())));
        let segments =
            Update::Reply(json!({"type":"job.segmentsResult","replyTo":"s","payload":[]}));
        assert!(!ui.unchanged_inspector_read(&segments));
        ui.inspector.segments = json!([]);
        assert!(ui.unchanged_inspector_read(&segments));
        ui.list.focus = Some("b".into());
        assert!(!ui.unchanged_inspector_read(&segments));
    }

    #[test]
    fn watch_renews_across_tabs_and_releases_once_when_hidden_or_idle() {
        let mut ui = ui(json!({"id":"a","state":"completed","torrent":{"seeding":true}}));
        let now = Instant::now();
        let renew = now + Duration::from_secs(45);
        let on = Some(json!({"on":true,"leaseSeconds":60}));
        let off = Some(json!({"on":false,"leaseSeconds":60}));
        ui.telemetry_reads(now);
        assert_eq!(ui.telemetry.watch_request(now, false), None);
        assert_eq!(ui.telemetry.watch_request(now, true), on);
        assert_eq!(ui.telemetry.next_tick(), Some(now + Duration::from_secs(1)));
        ui.inspector.tab = 5;
        assert_eq!(ui.telemetry_reads(now), ["torrent.options"]);
        assert_eq!(ui.telemetry.next_tick(), Some(renew));
        let early = renew - Duration::from_secs(1);
        assert_eq!(ui.telemetry.watch_request(early, true), None);
        assert_eq!(ui.telemetry.watch_request(renew, true), on);
        ui.telemetry.reset_target();
        assert_eq!(ui.telemetry.watch_request(renew, true), off);
        assert_eq!(ui.telemetry.watch_request(renew, true), None);
        assert_eq!(ui.telemetry.next_tick(), None);
        ui.telemetry_reads(renew);
        assert_eq!(ui.telemetry.watch_request(renew, true), on);
        ui.jobs[0]["torrent"]["seeding"] = json!(false);
        ui.telemetry_reads(renew);
        assert_eq!(ui.telemetry.watch_request(renew, true), off);
    }

    #[test]
    fn unknown_watch_is_suppressed_until_reconnect() {
        let mut ui = ui(json!({"id":"a","state":"downloading","torrent":{}}));
        let now = Instant::now();
        ui.telemetry_reads(now);
        assert!(ui.telemetry.watch_request(now, true).is_some());
        let mut reply = json!({"type":"host.actionResult","payload":{"message":"Unknown message type: torrent.watch"}});
        assert!(ui.telemetry_reply("torrent.watch", None, &mut reply));
        ui.telemetry.reset_target();
        ui.telemetry_reads(now);
        assert!(ui.telemetry.watch_request(now, true).is_none());
        ui.telemetry = Default::default();
        ui.telemetry_reads(now);
        assert!(ui.telemetry.watch_request(now, true).is_some());
    }

    #[test]
    fn redraws_do_not_poll_or_delay_refresh_and_idle_stops() {
        let mut ui = ui(json!({"id":"a","state":"downloading"}));
        let now = Instant::now();
        assert!(!ui.telemetry_reads(now).is_empty());
        let tick = ui.telemetry.deadline.unwrap();
        assert!(ui.telemetry_reads(now).is_empty());
        assert!(!ui.telemetry_reads(tick).is_empty());
        ui.jobs[0]["state"] = json!("paused");
        assert!(!ui.telemetry_reads(tick).is_empty());
        assert!(ui.telemetry.deadline.is_none());
        assert!(ui.telemetry_reads(tick + Duration::from_secs(5)).is_empty());
        ui.hide_inspector = true;
        assert!(ui.telemetry_target().is_none());
        ui.hide_inspector = false;
        ui.pane.w = 0.;
        assert!(ui.telemetry_target().is_none());
        ui.pane.w = 420.;
        ui.online = false;
        assert!(ui.telemetry_target().is_none());
    }

    #[test]
    fn completion_discards_old_reply_and_replaces_only_blocked_read_once() {
        for paint_first in [false, true] {
            let mut ui = ui(json!({"id":"a","state":"downloading","activeConnections":1}));
            let now = Instant::now();
            assert_eq!(ui.telemetry_reads(now), ["speed.history", "job.segments"]);
            ui.pending
                .insert("old".into(), ("speed.history".into(), Some("a".into())));
            ui.jobs[0]["state"] = json!("completed");
            if paint_first {
                assert_eq!(ui.telemetry_reads(now), ["job.segments"]);
                assert!(ui.telemetry_reads(now).is_empty());
            }
            ui.inspector.history = json!({"jobId":"a","bytesPerSecond":[7]});
            let stale = Update::Reply(json!({"type":"speed.historyResult","replyTo":"old",
                "payload":ui.inspector.history}));
            assert!(!ui.unchanged_inspector_read(&stale));
            assert!(ui.take_pending_reply("old").is_none());
            assert!(!ui.pending.contains_key("old"));
            let reads = ui.telemetry_reads(now);
            if paint_first {
                assert_eq!(reads, ["speed.history"]);
            } else {
                assert_eq!(reads, ["speed.history", "job.segments"]);
            }
            ui.pending
                .insert("new".into(), ("speed.history".into(), Some("a".into())));
            assert!(ui.take_pending_reply("new").is_some());
            assert!(ui.telemetry_reads(now + Duration::from_secs(5)).is_empty());
            assert!(ui.telemetry.deadline.is_none());
        }
    }

    #[test]
    fn slow_current_read_is_not_invalidated_by_an_ordinary_tick() {
        let mut ui = ui(json!({"id":"a","state":"downloading"}));
        ui.inspector.tab = 1;
        let now = Instant::now();
        assert_eq!(ui.telemetry_reads(now), ["job.connections"]);
        ui.pending
            .insert("slow".into(), ("job.connections".into(), Some("a".into())));
        assert!(ui.telemetry_reads(now + Duration::from_secs(2)).is_empty());
        assert!(ui.take_pending_reply("slow").is_some());
    }

    #[test]
    fn shared_files_drain_through_edit_invalidation_without_a_second_final_read() {
        let mut ui = ui(json!({"id":"a","state":"downloading","torrent":{}}));
        ui.inspector.tab = 1;
        let now = Instant::now();
        assert_eq!(ui.telemetry_reads(now), ["torrent.files"]);
        ui.pending
            .insert("old".into(), ("torrent.files".into(), Some("a".into())));
        ui.request_files("a", false);
        ui.request_files("a", true);
        ui.jobs[0]["state"] = json!("completed");
        assert!(ui.take_pending_reply("old").is_some());
        let read = &ui.file_reads["old"];
        assert!(read.edited && read.inline && read.inspector);
        assert!(ui.telemetry_reads(now).is_empty());
        assert!(ui.telemetry.deadline.is_none());
    }

    #[test]
    fn tabs_limit_live_reads_and_seeding_keeps_peers_live() {
        let mut ui = ui(json!({"id":"a","state":"downloading"}));
        ui.inspector.tab = 1;
        assert_eq!(ui.telemetry_target().unwrap().live, ["job.connections"]);
        ui.inspector.tab = 2;
        assert!(ui.telemetry_target().is_none());
        ui.jobs[0] = json!({"id":"a","state":"completed","torrent":{"seeding":true}});
        for (tab, kind) in [
            "torrent.files",
            "torrent.peers",
            "torrent.trackers",
            "torrent.pieces",
        ]
        .into_iter()
        .enumerate()
        {
            ui.inspector.tab = tab + 1;
            let target = ui.telemetry_target().unwrap();
            assert!(target.running);
            assert_eq!(target.live, [kind]);
        }
        ui.inspector.tab = 5;
        let options = ui.telemetry_target().unwrap();
        assert!(!options.running && options.live.is_empty());
        assert_eq!(options.once, ["torrent.options"]);
    }

    #[test]
    fn outstanding_reads_and_replies_are_scoped_to_kind_and_job() {
        let mut ui = ui(json!({"id":"a","state":"downloading"}));
        ui.pending
            .insert("total".into(), ("speed.history".into(), None));
        assert!(!ui.telemetry_pending("speed.history", "a"));
        ui.pending
            .insert("one".into(), ("speed.history".into(), Some("a".into())));
        assert!(ui.telemetry_pending("speed.history", "a"));
        assert!(!ui.telemetry_pending("speed.history", "b"));
        assert!(!ui.telemetry_pending("job.connections", "a"));
        let mut msg = json!({"type":"speed.historyResult","payload":{"jobId":"a"}});
        assert!(ui.telemetry_reply("job.connections", Some("a"), &mut msg));
        assert!(ui.telemetry_reply("speed.history", Some("b"), &mut msg));
        assert!(ui.telemetry_reply("speed.history", None, &mut msg));
        ui.inspector.tab = 1;
        assert!(ui.telemetry_reply("speed.history", Some("a"), &mut msg));
        assert!(ui.inspector.history.is_null());
        ui.inspector.tab = 0;
        assert!(ui.telemetry_reply("speed.history", Some("a"), &mut msg));
        assert_eq!(ui.inspector.history["jobId"], "a");
    }

    #[test]
    fn package_history_follows_the_only_unfinished_member_not_file_focus() {
        let mut ui = ui(json!({"id":"a","state":"completed"}));
        ui.jobs.push(json!({"id":"b","state":"downloading"}));
        ui.list.package = Some("g".into());
        ui.list.groups.push(json!({"id":"g","jobIds":["a","b"]}));
        ui.inspector.selected_file = "a".into();
        assert_eq!(ui.telemetry_target().unwrap().job, "b");
        ui.jobs[0]["state"] = json!("queued");
        assert!(ui.telemetry_target().is_none());
    }
}
