use super::*;

impl Desktop {
    pub(super) fn defer_options_close(&mut self) -> bool {
        if !self.screens.options.visible() {
            return false;
        }
        if self.overlay.visible() || self.screens.options.busy() {
            return true;
        }
        if self.screens.options.closing_draft() {
            self.overlay.discard_options("window.close", None);
            return true;
        }
        if self.screens.options.dirty() {
            // A nested picker, combo or consent prompt owns Cancel first.
            self.screens.options.action("options.cancel");
            return true;
        }
        false
    }

    // Intercept before the ordinary screen gate. A dirty draft stays mounted
    // under the confirmation, including its separate This PC connection.
    pub(super) fn defer_options_switch(&mut self, id: &str) -> bool {
        if !self.screens.options.visible() {
            return false;
        }
        if self.overlay.confirming_options() || self.options_switch_blocked(id) {
            return true;
        }
        let target = self.numbered_target(id).cloned();
        if id.starts_with("server.number:") && target.is_none() {
            self.notice = "No saved server at that number.".into();
            return true;
        }
        if self.screens.options.dirty() {
            self.overlay.discard_options(id, target);
            return true;
        }
        self.close_options_for_switch();
        if id == "options.allLocal" {
            self.switch_to_local_options();
            return true;
        }
        false
    }

    fn numbered_target(&self, id: &str) -> Option<&Value> {
        let n = id.strip_prefix("server.number:")?.parse::<usize>().ok()?;
        self.managed.entries.get(n.checked_sub(1)?)
    }

    fn options_switch_blocked(&mut self, id: &str) -> bool {
        if matches!(id, "options.cancel" | "window.close") {
            return self.screens.options.busy();
        }
        if self.screens.options.busy()
            || self.managed.ui.visible()
            || self.server_switch_blocked_except_options()
        {
            self.notice = "Finish the current action before switching servers.".into();
            return true;
        }
        match id {
            "options.allLocal" => !self.managed.remote(),
            "edit-server" | "pair-again" => {
                self.online || !self.disconnected || self.managed.current_id().is_none()
            }
            _ => false,
        }
    }

    fn close_options_for_switch(&mut self) {
        self.screens.options.force_cancel();
        self.screens.local_options = None;
    }

    fn switch_to_local_options(&mut self) {
        let epoch = self.managed.epoch;
        self.server_action("local");
        // Switching rebuilds Desktop. Arm only the new local session.
        if self.managed.epoch != epoch && !self.managed.remote() {
            self.reopen_options = true;
        }
    }

    pub(super) fn options_guard_action(&mut self, id: &str) -> bool {
        if !self.overlay.confirming_options() {
            if self.screens.options.visible() {
                // Only the server picker may run from the Options palette.
                // Leave it to server_action to recheck busy state and draft.
                if self.overlay.visible() {
                    if id == "cancel" {
                        self.overlay.close();
                    }
                    return id != "server";
                }
                if id == "palette" {
                    if !self.options_switch_blocked("server")
                        && (!self.screens.options.dirty() || self.screens.options.closing_draft())
                    {
                        self.overlay.open(id);
                    }
                    return true;
                }
            }
            if id == "queue.discard" && self.screens.queues.confirm_window_discard() {
                self.lifecycle.close_after_discard = true;
                return true;
            }
            if id == "options.cancel" && self.screens.options.closing_draft() {
                self.overlay.discard_options(id, None);
                return true;
            }
            return id == "confirm.discardOptions"
                || (id == "options.allLocal" && self.defer_options_switch(id));
        }
        if id == "cancel" {
            self.overlay.close();
        } else if id == "confirm.discardOptions"
            && let Some((action, target)) = self.overlay.take_options_switch()
            && self.screens.options.visible()
            && !self.options_switch_blocked(&action)
        {
            // The list can refresh while the prompt is open. Compare the
            // reviewed row, including address and pairing, before teardown.
            if self.numbered_target(&action) != target.as_ref() {
                self.notice = "The saved server changed. Choose it again.".into();
                return true;
            }
            self.close_options_for_switch();
            if matches!(action.as_str(), "options.cancel" | "window.close") {
                self.resume_intake();
                self.lifecycle.close_after_discard = action == "window.close";
            } else if action == "options.allLocal" {
                self.switch_to_local_options();
            } else {
                self.server_action(&action);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Desktop {
        let mut d = Desktop::default();
        d.managed_seed_for_test();
        d.screens.options.open(
            &json!({"capabilities":["settings","settingsCompareAndSwap"]}),
            &json!({"revision":1,"theme":"Light"}),
            false,
        );
        d.screens.options.action("options.choose:theme:Dark");
        assert!(d.screens.options.dirty());
        d
    }

    #[test]
    fn window_close_requires_explicit_discard_and_never_retargets_a_prompt() {
        let mut d = draft();
        assert!(d.defer_options_close());
        assert_eq!(d.overlay.focused(), "cancel");
        d.options_guard_action("cancel");
        assert!(d.screens.options.dirty() && !d.lifecycle.close_after_discard);
        d.options_guard_action("options.cancel");
        assert!(d.defer_options_close());
        d.options_guard_action("confirm.discardOptions");
        assert!(!d.screens.options.visible() && !d.lifecycle.close_after_discard);

        let mut d = draft();
        assert!(d.defer_options_close());
        d.options_guard_action("confirm.discardOptions");
        assert!(!d.screens.options.visible() && d.lifecycle.close_after_discard);
        assert!(!d.defer_options_close());
    }

    #[test]
    fn window_close_dismisses_a_nested_combo_before_asking_about_the_draft() {
        let mut d = draft();
        d.screens.options.action("options.combo:theme");
        assert!(!d.screens.options.closing_draft());
        assert!(d.defer_options_close());
        assert!(d.screens.options.closing_draft() && !d.overlay.visible());
        assert!(d.defer_options_close() && d.overlay.confirming_options());
    }

    #[test]
    fn window_close_cannot_interrupt_save_or_queue_an_exit_after_it() {
        for prompt_first in [false, true] {
            let mut d = draft();
            if prompt_first {
                assert!(d.defer_options_close());
            }
            assert_eq!(
                d.screens.options.action("options.apply").unwrap().0,
                "settings.get"
            );
            assert!(d.defer_options_close());
            d.options_guard_action("confirm.discardOptions");
            assert!(d.screens.options.visible() && d.screens.options.busy());
            assert!(!d.lifecycle.close_after_discard && !d.overlay.visible());
        }
    }

    #[test]
    fn options_palette_only_allows_guarded_server_switches() {
        let mut d = draft();
        assert!(d.options_shortcut('k', false));
        assert_eq!(d.overlay.focused(), "palette.query");
        d.command("options.apply");
        assert!(!d.screens.options.busy());
        d.command("cancel");
        assert!(!d.overlay.visible() && d.screens.options.dirty());

        d.options_shortcut('k', false);
        d.command("server");
        assert!(d.overlay.confirming_options() && d.screens.options.dirty());
        assert_eq!(d.overlay.focused(), "cancel");
        d.command("cancel");
        assert!(d.screens.options.dirty() && !d.managed.ui.visible());

        d.options_shortcut('k', false);
        d.command("server");
        d.command("confirm.discardOptions");
        assert!(!d.screens.options.visible() && !d.overlay.visible());
        assert!(d.managed.ui.visible());

        let mut d = draft();
        d.screens.options.action("options.apply");
        d.options_shortcut('k', false);
        assert!(d.screens.options.busy() && !d.overlay.visible());
    }

    #[test]
    fn keep_and_repeated_discard_cannot_replay_a_switch() {
        let mut d = draft();
        d.server_action("server.number:1");
        assert_eq!(d.overlay.focused(), "cancel");
        d.options_guard_action("cancel");
        d.options_guard_action("confirm.discardOptions");
        assert!(d.screens.options.dirty() && !d.managed.remote());
        d.server_action("server.number:1");
        d.options_guard_action("confirm.discardOptions");
        assert_eq!(d.managed.current_id(), Some("unavailable"));
        d.options_guard_action("confirm.discardOptions");
        assert_eq!(d.managed.epoch, 1);
        assert!(!d.screens.options.visible() && !d.overlay.visible());
    }

    #[test]
    fn missing_changed_or_busy_target_preserves_the_draft() {
        let mut d = draft();
        d.server_action("server.number:2");
        assert!(!d.overlay.visible());
        d.server_action("server.number:1");
        d.managed.entries[0]["pairing"] = json!("changed");
        d.options_guard_action("confirm.discardOptions");
        assert!(d.screens.options.dirty() && !d.managed.remote());
        d.server_action("server.number:1");
        d.pending
            .insert("write".into(), ("settings.update".into(), None));
        d.options_guard_action("confirm.discardOptions");
        d.server_action("server.number:1");
        assert!(!d.overlay.visible() && d.screens.options.dirty());
        assert_eq!(d.managed.epoch, 0);
    }

    #[test]
    fn saving_options_blocks_even_a_read_only_preflight() {
        let mut d = draft();
        let request = d.screens.options.action("options.apply").unwrap();
        assert_eq!(request.0, "settings.get");
        d.server_action("server.number:1");
        assert!(d.screens.options.busy() && !d.overlay.visible());
        assert_eq!(d.managed.epoch, 0);
    }

    #[test]
    fn dirty_all_local_requires_explicit_discard() {
        let mut d = Desktop::default();
        d.managed_seed_for_test();
        d.server_action("server.number:1");
        d.screens.options.open(
            &json!({"hostKind":"server","capabilities":["settings","settingsCompareAndSwap"]}),
            &json!({"revision":31,"useCategoryFolders":true}),
            true,
        );
        d.screens
            .options
            .action("options.toggle:useCategoryFolders");
        d.options_guard_action("options.allLocal");
        d.options_guard_action("cancel");
        assert!(d.managed.remote() && d.screens.options.dirty() && !d.reopen_options);
        d.options_guard_action("options.allLocal");
        d.options_guard_action("confirm.discardOptions");
        assert!(!d.managed.remote() && d.reopen_options);
        assert_eq!(d.managed.epoch, 2);
    }

    #[test]
    fn clean_local_options_waits_for_the_new_host() {
        let mut d = Desktop::default();
        d.managed_seed_for_test();
        d.server_action("server.number:1");
        d.screens
            .options
            .open(&json!({}), &json!({"revision":1}), true);
        assert!(d.options_guard_action("options.allLocal"));
        assert!(!d.managed.remote() && d.reopen_options);
        assert!(!d.screens.options.visible() && !d.overlay.visible());
        d.apply(Update::Ready {
            hello: json!({"hostKind":"windows"}),
            snapshot: json!({"jobs":[],"settings":{"revision":2}}),
        });
        assert!(d.screens.options.visible() && !d.reopen_options);
    }
}
