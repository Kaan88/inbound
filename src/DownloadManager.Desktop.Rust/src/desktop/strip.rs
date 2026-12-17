use super::*;

impl Desktop {
    fn strip_removable(&self) -> bool {
        self.online
            && self.supports("removeSelectionGuard")
            && !self.pending_write()
            && self.undo.is_none()
            && !self.list.has_package_selection()
            && self.list.provider_selected.is_empty()
            && self.list.focused_torrent_file().is_none()
            && (1..=4096).contains(&self.list.selected.len())
            && self
                .visible()
                .iter()
                .filter(|j| {
                    j["id"]
                        .as_str()
                        .is_some_and(|k| self.list.selected.contains(k))
                        && filters::is_completed_removable(j, &self.list)
                })
                .count()
                == self.list.selected.len()
    }

    pub(super) fn strip_enabled(&self, id: &str) -> bool {
        match id {
            filters::REMOVE_COMPLETED => self.strip_removable(),
            "stop" | "resume" => self.online && self.supports("jobs") && !self.pending_write(),
            "archive.passwordSelected" => {
                self.online
                    && self.supports("archives")
                    && !self.pending_write()
                    && self.archive.can_password_selected(
                        &self.jobs,
                        &self.list.groups,
                        self.list.package.as_deref(),
                        &self.list.selected,
                    )
            }
            _ if id.starts_with("inspector.") => {
                let Some(job) = self
                    .detail_id()
                    .filter(|key| {
                        self.list.selected.len() == 1 && self.list.selected.contains(*key)
                    })
                    .and_then(|key| self.visible().iter().find(|j| j["id"] == key))
                else {
                    return false;
                };
                self.online
                    && match id {
                        "inspector.queue" => {
                            self.supports("settings")
                                && queue_menu::waiting_note(&self.settings, job).is_some()
                        }
                        "inspector.folder" => self.shell_file_allowed(job, false),
                        "inspector.float" => self.mini_target().is_some(),
                        _ => self.supports("jobs") && !self.pending_write(),
                    }
            }
            _ => true,
        }
    }

    pub(super) fn remove_strip_selection(&mut self) {
        if !self.shell_input() || !self.strip_removable() {
            return;
        }
        self.removal = self
            .visible()
            .iter()
            .filter(|job| {
                job["id"]
                    .as_str()
                    .is_some_and(|key| self.list.selected.contains(key))
            })
            .cloned()
            .collect();
        // Reuse the list-only confirmation and Host-side completed-state guard.
        self.overlay.open(filters::REMOVE_COMPLETED);
    }
}

#[test]
fn strip_confirmation_freezes_only_visible_completed_jobs_and_never_offers_payload_deletion() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready{hello:json!({"capabilities":["jobs","removeSelectionGuard"]}),
        snapshot:json!({"jobs":[{"id":"a","state":"completed"},{"id":"b","state":"completed"},{"id":"c","state":"downloading"}],"settings":{}})});
    for invalid in ["hidden", "c"] {
        ui.list.selected = HashSet::from(["a".into(), invalid.into()]);
        ui.command(filters::REMOVE_COMPLETED);
        assert!(!ui.overlay.visible() && ui.removal.is_empty());
    }
    ui.list.selected = HashSet::from(["a".into()]);
    ui.command(filters::REMOVE_COMPLETED);
    assert!(ui.overlay.completed_only() && ui.overlay.visible());
    assert_eq!(ui.removal.len(), 1);
    assert_eq!(ui.removal[0]["id"], "a");
    ui.command("confirm.remove");
    assert!(ui.undo.is_some() && ui.pending.is_empty());
    ui.command("change.dismiss");
    assert!(ui.undo.is_none() && ui.pending.is_empty());
}
