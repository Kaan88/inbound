use super::*;

impl Queues {
    pub(crate) fn suspend(&mut self, reading_settings: bool) {
        self.offline = true;
        self.uncertain |= self.pending.take().is_some() && !reading_settings;
        self.continuing = false;
        self.failure(if self.uncertain {
            "Connection lost during a save. Close and verify before trying again."
        } else {
            "Disconnected. Your changes are kept until you close."
        });
    }

    pub(crate) fn resume(&mut self, hello: &Value, settings: &Value, jobs: &[Value]) {
        self.offline = false;
        self.completion_host = CompletionHost::from_hello(hello);
        self.caps = list(&hello["capabilities"])
            .iter()
            .map(|v| text(v).to_owned())
            .collect();
        self.reply("jobs.snapshot", &json!({"jobs":jobs}));
        if self.uncertain {
            self.failure("Save outcome unknown. Close and verify before trying again.");
            return;
        }
        if self.dirty() && self.caps.iter().all(|c| c != "settingsCompareAndSwap") {
            self.notice = "Read only: Host permissions changed.".into();
        } else {
            self.notice = "Reconnected. Review changes before saving.".into();
        }
        self.live_settings(settings);
    }

    pub(crate) fn live_settings(&mut self, settings: &Value) {
        // Never retarget an editor, a confirmation or a staged change by index.
        if !matches!(self.page, Page::List | Page::Scheduler | Page::Files)
            || self.uncertain
            || !settings["queues"].is_array()
            || settings["revision"].as_u64() < self.saved["revision"].as_u64()
            || self
                .deferred_settings
                .as_ref()
                .is_some_and(|last| settings["revision"].as_u64() < last["revision"].as_u64())
        {
            return;
        }
        if self.pending.is_some() || self.continuing || self.dirty() && !self.choose_destination {
            if !self.moves.is_empty() {
                self.deferred_settings = Some(settings.clone());
            }
            return;
        }
        // Only file drafts can survive a refresh. Orders are keyed by ID,
        // so verify their generations before loading a replacement snapshot.
        if self.choose_destination || self.page == Page::Files {
            let retained = |q: &Value| {
                list(&settings["queues"])
                    .iter()
                    .any(|new| new["id"] == q["id"] && new["generation"] == q["generation"])
            };
            if self.saved != self.draft
                || !retained(self.q())
                || self
                    .orders
                    .keys()
                    .any(|id| !self.queues().iter().any(|q| q["id"] == *id && retained(q)))
            {
                return;
            }
        }
        self.deferred_settings = None;
        let selected = self.q()["id"].clone();
        let generation = self.q()["generation"].clone();
        let file = self.files().get(self.file).map(|j| j["id"].clone());
        let destination = self
            .destination
            .and_then(|i| self.queues().get(i))
            .map(|q| (q["id"].clone(), q["generation"].clone()));
        self.load(settings.clone(), &selected);
        self.file = if self.q()["id"] == selected && self.q()["generation"] == generation {
            self.files()
                .iter()
                .position(|j| Some(&j["id"]) == file.as_ref())
                .unwrap_or(usize::MAX)
        } else {
            usize::MAX
        };
        self.destination = destination.and_then(|(id, generation)| {
            self.queues().iter().position(|q| {
                q["id"] == id && q["generation"] == generation && q["id"] != self.q()["id"]
            })
        });
    }

    pub(super) fn refresh_after_moves(&mut self) {
        if let Some(settings) = self.deferred_settings.take() {
            self.live_settings(&settings);
        }
    }

    // A draft may have been staged locally before reconnecting with fewer rights.
    pub(super) fn permits_completion_changes(&self, settings: &Value) -> bool {
        let actions = self.completion_actions();
        if settings["allowSystemCompletionActions"] != self.saved["allowSystemCompletionActions"]
            && !(actions && self.has("programSettings"))
        {
            return false;
        }
        if actions {
            return true;
        }
        list(&settings["schedules"]).iter().all(|s| {
            let before = list(&self.saved["schedules"])
                .iter()
                .find(|old| old["id"] == s["id"])
                .unwrap_or(&Value::Null);
            // Deletion is allowed, as are renames and remote transfer edits.
            if self.trigger_locked(s) || self.trigger_locked(before) {
                return merge::SCHEDULE
                    .iter()
                    .all(|&key| matches!(key, "name" | "siteTransfers") || s[key] == before[key]);
            }
            s["forceShutdown"] == before["forceShutdown"]
                && (before.is_null() || s["shutdownMode"] == before["shutdownMode"])
        })
    }

    pub(crate) fn checked_settings(&self, request: &Value, fresh: &Value) -> Result<Value, String> {
        if !self.can_schedule()
            || request["expectedRevision"] != self.saved["revision"]
            || !self.permits_completion_changes(&request["settings"])
        {
            return Err("Queue permissions changed. Review settings again.".into());
        }
        let settings = merge::merge(&self.saved, &request["settings"], fresh)?;
        Ok(json!({"settings":settings,"expectedRevision":fresh["revision"]}))
    }
}
