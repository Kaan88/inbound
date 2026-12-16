use super::*;
use std::time::{Duration, Instant};

pub(super) const TIMER: &str = "desktop.undo";

enum Change {
    Order(Value),
    Cleanup(Vec<Value>),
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

impl Desktop {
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

    pub(super) fn offer_cleanup(&mut self, rows: Vec<Value>) {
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
                "Removing {} completed entries in 10 seconds. Files stay on disk.",
                rows.len()
            ),
            change: Change::Cleanup(rows),
        });
    }

    pub(super) fn cancel_obscured_cleanup(&mut self) {
        if !self.notice.is_empty()
            && matches!(
                self.undo.as_ref().map(|o| &o.change),
                Some(Change::Cleanup(_))
            )
        {
            self.undo = None;
            self.notice.push_str(" Cleanup cancelled.");
        }
    }

    pub(super) fn finish_offer(&mut self, cancel: bool) {
        let Some(offer) = self.undo.take() else {
            return;
        };
        match offer.change {
            Change::Order(body) if cancel => {
                if !self.can_control_queue()
                    || !self.supports("queueMoveNext")
                    || self.send("queue.action", body, false).is_none()
                {
                    self.notice = "Order not restored. Check the queue.".into();
                }
            }
            Change::Cleanup(rows) if !cancel => {
                if self.pending_write() || !self.shell_input() || !self.notice.is_empty() {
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
        ui.offer_cleanup(vec![json!({"id":"finished","state":"completed"})]);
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
