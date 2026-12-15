use super::*;

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;

pub(super) const UNCLEAR: &str = "Move unconfirmed. Reopen to verify.";

#[derive(Default)]
pub(super) struct Batch {
    // Confirmed rejections rotate to the back for the next manual Apply.
    rejected: usize,
    failures: Vec<String>,
}

impl Batch {
    pub(super) fn failed(&self) -> bool {
        !self.failures.is_empty()
    }
}

fn touches(m: &Value, id: i64) -> bool {
    m["expectedQueueId"] == id || m["queueId"] == id
}

impl Queues {
    pub(super) fn order_uncertain(&self, id: i64) -> bool {
        self.uncertain_moves.iter().any(|m| touches(m, id))
    }

    fn independent_order(&self) -> Option<i64> {
        self.orders.keys().copied().find(|&id| {
            !self.order_uncertain(id)
                && !self.moves.iter().any(|m| touches(m, id))
                && self
                    .queues()
                    .iter()
                    .any(|q| identity(q) == Some(id) && !self.membership_changed(q))
        })
    }

    pub(super) fn move_failed(
        &mut self,
        request: Value,
        error: &str,
        rejected: bool,
        interrupted: bool,
    ) {
        self.moves.pop_front();
        let name = self
            .jobs
            .iter()
            .find(|j| j["id"] == request["jobId"])
            .map(|j| text(&j["fileName"]))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| text(&request["jobId"]));
        self.batch.failures.push(format!(
            "{name}: {}",
            if rejected { error } else { UNCLEAR }
        ));
        if rejected {
            self.moves.push_back(request);
            self.batch.rejected += 1;
        } else {
            // Never offer to resend an ambiguous move or write an order
            // depending on its outcome, even on another manual Apply.
            self.uncertain_moves.push(request);
        }
        self.after_failure(interrupted);
    }

    pub(super) fn after_failure(&mut self, interrupted: bool) {
        self.continuing = !interrupted
            && (self.moves.len() > self.batch.rejected || self.independent_order().is_some());
        self.notice = format!(
            "{} saved, {} failed. {}{}",
            self.applied,
            self.batch.failures.len(),
            if self.uncertain_moves.is_empty() {
                ""
            } else {
                "Reopen to verify. "
            },
            self.batch.failures.join("; ")
        );
    }

    pub(super) fn apply_files(&mut self) -> Option<Command> {
        if !self.has("jobs") || (!self.moves.is_empty() && !self.has("queueConditionalMove")) {
            self.failure("Host permissions changed. Reopen before moving files.");
            return None;
        }
        if self.moves.len() > self.batch.rejected {
            return self.send("job.moveToQueue", self.moves.front()?.clone());
        }
        if let Some(id) = self.independent_order() {
            let source = self.queues().iter().find(|q| identity(q) == Some(id))?;
            return self.send(
                "queue.action",
                json!({
                    "action":"reorderfiles", "queueId":id,
                    "expectedQueueGeneration":source["generation"], "jobOrder":self.orders[&id]
                }),
            );
        }
        if !self.orders.is_empty() {
            self.failure(if self.orders.keys().any(|&id| self.order_uncertain(id)) {
                UNCLEAR
            } else {
                MEMBERSHIP_CHANGED
            });
        }
        None
    }

    // Only a manual Apply can accept the exact preview shown since the
    // previous Apply. Neither a Host event nor a chained save is consent.
    pub(super) fn review_order(&mut self) {
        let previous = self.review.take();
        if !self.moves.is_empty() || self.saved != self.draft || self.independent_order().is_some()
        {
            return;
        }
        let Some((index, id)) = self.queues().iter().enumerate().find_map(|(i, q)| {
            let id = identity(q)?;
            (!self.order_uncertain(id) && self.membership_changed(q)).then_some((i, id))
        }) else {
            return;
        };
        let visible =
            self.selected == index && (self.page == Page::Files || self.tab == Tab::Files);
        if !visible {
            self.select(index);
            self.tab = Tab::Files;
        }
        // files() ranks surviving IDs by the draft and places new arrivals
        // after them within their priority band.
        let preview = (
            id,
            self.files()
                .iter()
                .map(|j| text(&j["id"]).to_owned())
                .collect(),
        );
        if visible && previous.as_ref() == Some(&preview) {
            self.orders.insert(id, preview.1);
        } else {
            self.review = Some(preview);
        }
    }
}
