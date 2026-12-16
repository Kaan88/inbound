use super::*;
use std::time::{Duration, Instant};

pub(super) const TIMER: &str = "desktop.undo";

enum Change {
    Order(Value),
    Meeting(String),
    Cleanup { rows: Vec<Value>, strip_only: bool },
}

pub(super) struct Offer {
    pub(super) until: Instant,
    pub(super) message: String,
    change: Change,
}

fn promote(q: &Value, job: &Value) -> Option<(Value, Value)> {
    if job["state"] != "queued" || job["isQueued"] != true || job["queueId"] != q["id"] {
        return None;
    }
    let id = job["id"].as_str()?;
    let order = q["jobOrder"].as_array()?;
    let prior = order.iter().position(|v| v == id);
    if prior == Some(0) {
        return None;
    }
    let mut updated = order.clone();
    if let Some(i) = prior {
        updated.remove(i);
    }
    updated.insert(0, json!(id));
    let body = json!({"action":"moveNext","nextJobId":id,"queueId":q["id"],
        "expectedQueueGeneration":q["generation"],"jobOrder":order});
    let mut undo = body.clone();
    undo["jobOrder"] = Value::Array(updated);
    undo["restoreIndex"] = json!(prior.map_or(-1, |i| i as i64));
    Some((body, undo))
}

impl Offer {
    pub(super) fn draw(
        &self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        contrast: Option<mdshared_ui::tokens::SystemColors>,
        editing: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        let (bg, fg, edge, link) = if let Some(c) = contrast {
            (c.window, c.window_text, c.window_text, c.hot_light)
        } else if dark {
            ([43; 3], [245; 3], [88; 3], [151, 211, 255])
        } else {
            ([255; 3], [30; 3], [180; 3], [0, 83, 156])
        };
        let compact = editing || area.w < 510.;
        let label = match self.change {
            Change::Meeting(_) => "End now",
            _ if compact => "Undo",
            _ => "Undo  Ctrl+Z",
        };
        let action = p.measure(Face::Semibold, 13., label).ceil() + 18.;
        let w = (p.measure(Face::Ui, 13., &self.message) + action + 66.)
            .ceil()
            .min((area.w - 12.).max(0.));
        let bar = Rect::new(area.cx() - w / 2., area.bottom() - 50., w, 40.);
        let close = Rect::new(bar.right() - 34., bar.y + 5., 30., 30.);
        let button = Rect::new(close.x - action, close.y, action, 30.);
        p.frame(bar, 9., bg, edge);
        p.text(
            Face::Ui,
            13.,
            bar.x + 14.,
            bar.cy(),
            &self.message,
            fg,
            (button.x - bar.x - 18.).max(0.),
        );
        p.text_center(Face::Semibold, 13., button, label, link);
        p.icon("M4 4L12 12M4 12L12 4", 14., close.cx(), close.cy(), fg);
        hit(bar, "noop");
        hit(button, "change.undo");
        hit(close, "change.dismiss");
    }
}

impl Desktop {
    pub(super) fn meeting_offer(&mut self, msg: &Value) {
        if self.meeting_start.as_deref() != msg["replyTo"].as_str()
            || self.meeting_start.take().is_none()
        {
            return;
        }
        if self.undo.is_none()
            && msg["payload"]["ok"] == true
            && msg["payload"]["enabled"] == true
            && let Some(revision) = msg["payload"]["revision"].as_u64()
            && let Some(end) = self
                .meeting_command()
                .filter(|s| s == &format!("limit:meeting:{revision}:false"))
        {
            self.undo = Some(Offer {
                until: Instant::now() + Duration::from_secs(10),
                message: self.limit_label(),
                change: Change::Meeting(end),
            });
        }
    }

    fn next_target(&self) -> Option<(&Value, &Value)> {
        if !self.can_control_queue()
            || !self.supports("queueMoveNext")
            || self.managed.remote()
            || self.list.package.is_some()
            || self.list.selected.len() != 1
            || !self.list.provider_selected.is_empty()
            || self.next_pending.is_some()
            || self.undo.is_some()
        {
            return None;
        }
        let id = self.list.selected.iter().next()?;
        let job = self.visible().iter().find(|j| j["id"] == *id)?;
        let q = crate::job_tools::queue(self.settings["queues"].as_array()?, &job["queueId"])?;
        Some((q, job))
    }

    pub(super) fn add_next_command(&mut self) {
        if let Some((queue, job)) = self.next_target()
            && let Some(pair) = promote(queue, job)
        {
            self.next_review = Some(pair);
            self.overlay.add_next();
        } else {
            self.next_review = None;
        }
    }

    pub(super) fn download_next(&mut self) {
        self.overlay.close();
        let reviewed = self.next_review.take();
        let live = self.next_target().and_then(|(q, j)| promote(q, j));
        if let Some((body, undo)) = live.filter(|v| Some(v) == reviewed.as_ref()) {
            if let Some(id) = self.send("queue.action", body, false) {
                self.next_pending = Some((id, undo));
            }
        } else {
            self.notice = "Selection or order changed. Review the queue again.".into();
        }
    }

    pub(super) fn order_reply(&mut self, msg: &Value, body: &Value) {
        if self
            .next_pending
            .as_ref()
            .is_some_and(|(id, _)| msg["replyTo"] == *id)
        {
            let (_, undo) = self.next_pending.take().unwrap();
            if msg["type"] == "settings.result" && body["ok"] == true {
                self.undo = Some(Offer {
                    until: Instant::now() + Duration::from_secs(10),
                    message: "Moved to the front. Priority and start rules still apply.".into(),
                    change: Change::Order(undo),
                });
            }
        }
    }

    pub(super) fn offer_cleanup(&mut self, rows: Vec<Value>, strip_only: bool) {
        if rows.is_empty()
            || self.undo.is_some()
            || self.pending_write()
            || !self.online
            || !self.supports("removeSelectionGuard")
        {
            self.notice = "Cleanup unavailable. Wait for pending changes and try again.".into();
            return;
        }
        self.notice.clear();
        self.undo = Some(Offer {
            until: Instant::now() + Duration::from_secs(10),
            message: format!(
                "Removing {} completed {} in 10 seconds. Files stay on disk.",
                rows.len(),
                if rows.len() == 1 { "entry" } else { "entries" }
            ),
            change: Change::Cleanup { rows, strip_only },
        });
    }

    pub(super) fn cancel_obscured_cleanup(&mut self) {
        if !self.notice.is_empty()
            && matches!(
                self.undo.as_ref().map(|o| &o.change),
                Some(Change::Cleanup { .. })
            )
        {
            self.undo = None;
            self.notice.push_str(" Cleanup cancelled.");
        }
    }

    pub(super) fn cancel_hidden_cleanup(&mut self) {
        if matches!(
            self.undo.as_ref().map(|o| &o.change),
            Some(Change::Cleanup { .. })
        ) {
            self.undo = None;
            self.notice = "Cleanup cancelled because the window was hidden.".into();
        }
    }

    pub(super) fn expire_offer(&mut self, hidden: bool, minimized: Option<bool>) {
        if hidden || minimized != Some(false) {
            self.cancel_hidden_cleanup();
        }
        self.finish_offer(false);
    }

    fn strip_jobs_still_removable(&self, rows: &[Value]) -> bool {
        let ids: HashSet<_> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
        ids.len() == rows.len()
            && self
                .jobs
                .iter()
                .filter(|job| {
                    job["id"].as_str().is_some_and(|id| ids.contains(id))
                        && filters::is_completed_removable(job, &self.list)
                })
                .count()
                == rows.len()
    }

    pub(super) fn finish_offer(&mut self, cancel: bool) {
        let Some(offer) = self.undo.take() else {
            return;
        };
        match offer.change {
            Change::Meeting(end) if cancel && self.meeting_command().as_deref() == Some(&end) => {
                self.command(&end)
            }
            Change::Order(body) if cancel => {
                if !self.can_control_queue()
                    || !self.supports("queueMoveNext")
                    || self.send("queue.action", body, false).is_none()
                {
                    self.notice = "Order not restored. Check the queue.".into();
                }
            }
            Change::Cleanup { rows, strip_only } if !cancel => {
                if (strip_only && !self.strip_jobs_still_removable(&rows))
                    || self.pending_write()
                    || !self.shell_input()
                    || !self.notice.is_empty()
                {
                    self.notice =
                        "Cleanup cancelled because the window or downloads changed.".into();
                } else {
                    self.start_removal(rows, true, false);
                }
            }
            _ => {}
        }
    }
}

#[test]
fn meeting_offer_requires_a_matching_start_and_never_ends_a_newer_meeting() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["settings","settingsCompareAndSwap","meetingLimit"]}),
        snapshot: json!({"jobs":[],"settings":{"revision":3}}),
    });
    let state = json!({"enabled":true,"ok":true,"revision":1,"untilUtc":"2026-12-15T15:45:12.1234567+00:00"});
    ui.observe_meeting(&state);
    ui.meeting_start = Some("mine".into());
    ui.meeting_offer(&json!({"replyTo":"other","payload":state}));
    assert!(ui.undo.is_none());
    ui.meeting_offer(&json!({"replyTo":"mine","payload":state}));
    assert!(ui.undo.is_some());
    ui.observe_meeting(
        &json!({"enabled":true,"revision":2,"untilUtc":"2026-12-15T16:45:12.1234567+00:00"}),
    );
    ui.command("change.undo");
    assert!(ui.undo.is_none() && ui.notice.is_empty() && ui.pending.is_empty());
}

#[test]
fn hidden_minimized_or_unknown_windows_cancel_delayed_removal() {
    for (hidden, minimized) in [(true, Some(false)), (false, Some(true)), (false, None)] {
        let mut ui = Desktop {
            online: true,
            hello: json!({"capabilities":["removeSelectionGuard"]}),
            ..Default::default()
        };
        ui.offer_cleanup(vec![json!({"id":"a","state":"completed"})], false);
        ui.command("noop");
        assert!(ui.notice.is_empty() && ui.undo.is_some());
        ui.expire_offer(hidden, minimized);
        assert!(ui.notice.contains("hidden") && ui.undo.is_none() && ui.pending.is_empty());
    }
}

#[test]
fn strip_cleanup_rechecks_every_job_at_expiry() {
    for change in [
        json!({"torrent":{"seeding":true}}),
        json!({"archive":{"state":"extracting"}}),
        json!({"needsPassword":true}),
    ] {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready{hello:json!({"capabilities":["jobs","removeSelectionGuard"]}),
            snapshot:json!({"jobs":[{"id":"a","state":"completed"},{"id":"b","state":"completed"}],"settings":{}})});
        ui.list.selected = HashSet::from(["a".into(), "b".into()]);
        ui.command(filters::REMOVE_COMPLETED);
        assert!(ui.strip_jobs_still_removable(&ui.removal));
        ui.command("confirm.remove");
        ui.jobs[1]
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        ui.expire_offer(false, Some(false));
        assert!(ui.notice.starts_with("Cleanup cancelled") && ui.pending.is_empty());
    }
}

#[test]
fn dismissing_a_cleanup_never_authorizes_removal() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"capabilities":["removeSelectionGuard"]}),
        ..Default::default()
    };
    ui.offer_cleanup(vec![json!({"id":"saved","state":"completed"})], false);
    assert!(ui.undo.is_some());
    ui.command("change.dismiss");
    ui.finish_offer(false);
    assert!(ui.undo.is_none() && ui.pending.is_empty() && ui.notice.is_empty());
}

#[test]
fn inverse_preserves_implicit_positions_and_requires_the_promoted_order() {
    let j = json!({"id":"b","isQueued":true,"queueId":2,"state":"queued"});
    for (order, index) in [(json!(["a", "c"]), -1), (json!(["a", "b", "c"]), 1)] {
        let q = json!({"id":2,"generation":"gen","jobOrder":order});
        let (forward, undo) = promote(&q, &j).unwrap();
        assert_eq!(forward["jobOrder"], order);
        assert_eq!(undo["jobOrder"], json!(["b", "a", "c"]));
        assert_eq!(undo["restoreIndex"], index);
        assert_eq!(undo["expectedQueueGeneration"], "gen");
        assert!(promote(&json!({"id":2,"jobOrder":undo["jobOrder"]}), &j).is_none());
    }
}

#[test]
fn only_the_correlated_successful_queue_reply_offers_undo() {
    let mut ui = Desktop {
        online: true,
        next_pending: Some(("order".into(), json!({"restoreIndex":-1}))),
        ..Default::default()
    };
    for id in ["other", "order"] {
        ui.pending.insert(id.into(), ("queue.action".into(), None));
        ui.apply(Update::Reply(json!({"type":"settings.result","replyTo":id,
            "payload":{"ok":true,"settings":{"revision":1}}})));
        assert_eq!(ui.undo.is_some(), id == "order");
    }
    ui.finish_offer(false);
    assert!(ui.undo.is_none() && ui.pending.is_empty());
}

#[test]
fn undo_or_an_obscuring_notice_discards_cleanup_without_sending() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"capabilities":["removeSelectionGuard"]}),
        ..Default::default()
    };
    for cancel in [true, false] {
        ui.offer_cleanup(vec![json!({"id":"finished","state":"completed"})], false);
        assert!(ui.undo.is_some() && ui.pending.is_empty());
        if cancel {
            ui.activate("change.undo", Mods::default());
            assert!(ui.notice.is_empty());
        } else {
            ui.notice = "Connection changed.".into();
            ui.cancel_obscured_cleanup();
            assert!(ui.notice.contains("Cleanup cancelled"));
        }
        assert!(ui.undo.is_none() && ui.pending.is_empty());
    }
}
