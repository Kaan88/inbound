//! Optional, local batch sizes. The shell correlates each file.metadata reply
//! by request ID. Add::probe locks submission across the whole serial pass.
use super::*;

const PER_CHECK: usize = 32;

#[derive(Default)]
pub(super) struct Metadata {
    remaining: VecDeque<usize>,
    current: Option<usize>,
    // A completed read with no usable length still counts towards this pass.
    sizes: HashMap<usize, Option<u64>>,
}

impl Add {
    fn size_candidate(&self, i: usize) -> bool {
        self.managed.is_none()
            && !self.auth
            && !self.review_state.routes_stale
            && self.rows.len() > 1
            && self.rows.get(i).is_some_and(|r| {
                r.selected
                    && !r.accepted
                    && r.problem.is_none()
                    && (r.via == Route::Direct
                        || (!self.provider_configured && r.via == Route::Plain))
                    && clipboard_url(&r.url)
            })
    }

    pub(super) fn can_check_sizes(&self) -> bool {
        self.review_state.panel == Panel::Closed
            && !self.busy()
            && self.uncertain.is_none()
            && self.probe.is_none()
            && (0..self.rows.len()).any(|i| self.size_candidate(i))
    }

    pub(super) fn check_sizes(&mut self) -> Option<(String, Value)> {
        if !self.can_check_sizes() {
            return None;
        }
        let candidates = (0..self.rows.len()).filter(|&i| self.size_candidate(i));
        let mut remaining: VecDeque<_> = candidates
            .clone()
            .filter(|i| !self.metadata.sizes.contains_key(i))
            .take(PER_CHECK)
            .collect();
        if remaining.is_empty() {
            remaining = candidates.take(PER_CHECK).collect();
            self.metadata.sizes.clear();
        }
        self.metadata.remaining = remaining;
        self.probe = Some(self.revision);
        self.notice.clear();
        self.control = Some("add.cancelCheck".into());
        self.next_size()
    }

    pub(super) fn size_button(&self) -> Option<(&'static str, &'static str)> {
        if self.rows.len() <= 1
            || self.managed.is_some()
            || self.review_state.panel != Panel::Closed
        {
            return None;
        }
        if self.probe.is_some() {
            Some(("add.cancelCheck", "Stop check"))
        } else {
            self.can_check_sizes()
                .then_some(("add.check", "Check sizes"))
        }
    }

    pub(super) fn stop_sizes(&mut self) {
        self.metadata.remaining.clear();
        self.metadata.current = None;
        self.probe = None;
        if self.control.as_deref() == Some("add.cancelCheck") {
            self.control = Some("add.check".into());
        }
    }

    pub(super) fn next_size(&mut self) -> Option<(String, Value)> {
        if self.probe != Some(self.revision) || self.metadata.current.is_some() {
            return None;
        }
        while let Some(i) = self.metadata.remaining.pop_front() {
            if self.size_candidate(i) {
                self.metadata.current = Some(i);
                return Some((
                    "file.metadata".into(),
                    json!({"url":self.rows[i].url,"headers":{}}),
                ));
            }
        }
        self.stop_sizes();
        None
    }

    pub(super) fn size_reply(&mut self, payload: &Value) {
        let Some(i) = self.metadata.current.take() else {
            return;
        };
        if self.probe != Some(self.revision) || self.managed.is_some() {
            self.stop_sizes();
            return;
        }
        if self.size_candidate(i) {
            let size = payload["totalBytes"]
                .as_u64()
                .filter(|_| payload["ok"] == true && payload["addRefused"] != true);
            self.metadata.sizes.insert(i, size);
        }
        if self.metadata.remaining.is_empty() {
            self.stop_sizes();
            if (0..self.rows.len())
                .any(|i| self.size_candidate(i) && !self.metadata.sizes.contains_key(&i))
            {
                self.notice = "Check sizes again for the remaining selected links.".into();
            }
        }
    }

    // Never present a partial total as the size of a folded range.
    pub(super) fn batch_size(&self, first: usize, count: usize) -> Option<u64> {
        (first..first + count).try_fold(0u64, |sum, i| {
            if !self.size_candidate(i) {
                return None;
            }
            sum.checked_add(self.metadata.sizes.get(&i).copied().flatten()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINKS: &str = "https://example.org/f[1-3].zip";

    #[test]
    fn explicit_serial_sizes_never_change_single_file_or_submission_state() {
        let mut add = Add::default();
        add.set_links(LINKS);
        assert!(add.action("add.next").is_none());
        for i in 1..=3 {
            let action = if i == 1 { "add.check" } else { "add.next" };
            let (kind, request) = add.action(action).unwrap();
            assert_eq!(kind, "file.metadata");
            assert_eq!(
                request,
                json!({"url":format!("https://example.org/f{i}.zip"),"headers":{}})
            );
            assert!(add.action("add.next").is_none());
            assert!(add.action("add.check").is_none());
            assert!(add.action("add.start").is_none());
            add.reply(
                "file.metadataResult",
                &json!({"ok":true,"totalBytes":i,"fileName":"ignored"}),
            );
            if i < 3 {
                assert!(add.action("add.later").is_none());
                assert_eq!(add.batch_size(0, 3), None);
            }
        }
        assert_eq!(add.batch_size(0, 3), Some(6));
        assert!(add.choices.needed.is_none() && add.choices.metadata_name.is_none());
        assert_eq!(add.action("add.start").unwrap().0, "job.add");
    }

    #[test]
    fn cancellation_edits_and_rebinding_retire_the_pass() {
        for change in ["cancel", "edit", "managed", "account"] {
            let mut add = Add::default();
            add.set_links(LINKS);
            add.action("add.check").unwrap();
            match change {
                "cancel" => {
                    add.action("add.cancelCheck");
                }
                "edit" => add.set_links("https://example.org/new[1-3]"),
                "managed" => add.set_managed(""),
                _ => add.provider_account_event(true),
            }
            if change != "cancel" {
                assert!(add.take_retired_probe());
            }
            add.reply("file.metadataResult", &json!({"ok":true,"totalBytes":7}));
            assert!(add.action("add.next").is_none());
            assert_eq!(add.batch_size(0, 1), None);
            if matches!(change, "managed" | "account") {
                assert!(add.action("add.check").is_none());
            }
        }
    }

    #[test]
    fn selection_is_snapshotted_and_rechecked_on_send_and_reply() {
        let mut add = Add::default();
        add.set_links(LINKS);
        add.action("add.row.2");
        add.action("add.check").unwrap();
        for i in 0..3 {
            add.action(&format!("add.row.{i}"));
        }
        add.reply("file.metadataResult", &json!({"ok":true,"totalBytes":7}));
        assert!(add.action("add.next").is_none());
        assert!(add.metadata.sizes.is_empty() && add.probe.is_none());
    }

    #[test]
    fn refused_and_missing_lengths_are_unknown_and_transport_failure_stops() {
        let mut add = Add::default();
        add.set_links(LINKS);
        add.action("add.check").unwrap();
        add.reply(
            "file.metadataResult",
            &json!({"ok":true,"addRefused":true,"totalBytes":8}),
        );
        add.action("add.next").unwrap();
        add.reply("file.metadataResult", &json!({"ok":true}));
        add.action("add.next").unwrap();
        add.failed("file.metadata", "private", false);
        assert!(!add.refused && !add.notice.contains("private"));
        assert_eq!(add.batch_size(0, 1), None);
        assert_eq!(add.batch_size(1, 1), None);
        assert!(add.probe.is_none() && add.action("add.next").is_none());
    }

    #[test]
    fn another_click_is_required_after_the_limit() {
        let mut add = Add::default();
        add.set_links(&format!("https://example.org/f[1-{}]", PER_CHECK + 1));
        for i in 0..PER_CHECK {
            add.action(if i == 0 { "add.check" } else { "add.next" })
                .unwrap();
            add.reply("file.metadataResult", &json!({"ok":true,"totalBytes":0}));
        }
        assert_eq!(add.batch_size(0, PER_CHECK), Some(0));
        assert!(add.action("add.next").is_none());
        let (_, request) = add.action("add.check").unwrap();
        assert_eq!(
            request["url"],
            format!("https://example.org/f{}", PER_CHECK + 1)
        );
    }
}
