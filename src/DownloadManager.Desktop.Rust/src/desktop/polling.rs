use super::*;
use std::time::{Duration, Instant};

impl Desktop {
    pub(super) fn schedule_history(&mut self, cx: &mut Cx<'_, Update>) {
        if !self.graph_timer
            && self.history_due()
            && !cx.hidden()
            && cx.window().is_minimized() != Some(true)
        {
            self.graph_timer = true;
            cx.timer_at("history.refresh", Instant::now() + Duration::from_secs(1));
        }
    }

    pub(super) fn animate_history(&self, cx: &Cx<'_, Update>) -> bool {
        self.graph
            && !self.graph_summary
            && self.online
            && self.shell_input()
            && self.hits.iter().any(|(_, id)| id == "graph:summary")
            && self.contrast.is_none()
            && !cx.hidden()
            && cx.window().is_minimized() != Some(true)
    }

    pub(super) fn history_due(&self) -> bool {
        self.online
            && (self.graph_refresh
                || self.jobs.iter().any(|j| {
                    matches!(
                        j["state"].as_str(),
                        Some("connecting" | "downloading" | "verifying" | "retryWaiting")
                    ) || j["state"] == "completed"
                        && j["torrent"]["seeding"] == true
                        && j["torrent"]["uploadRate"]
                            .as_f64()
                            .is_some_and(|rate| rate >= 1.)
                }))
    }

    pub(super) fn suspend_graph(&mut self) {
        self.chart.cancel_scroll();
        self.graph_suspended.get_or_insert_with(Instant::now);
    }

    // A slow reply can itself cause a repaint. Only a real suspension
    // authorizes a backfill, consumed by the first visible paint.
    pub(super) fn resume_history(&mut self, now: Instant) -> bool {
        self.graph_suspended
            .take()
            .is_some_and(|last| now.duration_since(last) > Duration::from_secs(5))
            && self.online
            && !self.graph_timer
    }

    fn stats_due(&mut self, visible: bool, tick: bool) -> bool {
        let open = self.online && self.statistics && self.info.visible();
        let resume = self.stats_suspended;
        self.stats_suspended = open && !visible;
        open && visible
            && (tick || resume)
            && !self
                .pending
                .values()
                .any(|(kind, _)| kind == "statistics.get")
    }

    fn refresh_stats(&mut self, visible: bool, tick: bool) {
        if self.stats_due(visible, tick) {
            // An automatic read must not reset the panel's keyboard focus.
            let request = self.info.action("info.refresh");
            self.request_panel(request);
        }
    }

    pub(super) fn schedule_stats(&mut self, cx: &mut Cx<'_, Update>, tick: bool) {
        let visible = !cx.hidden() && cx.window().is_minimized() != Some(true);
        self.refresh_stats(visible, tick);
        let arm = visible && self.online && self.statistics && self.info.visible();
        if arm != self.stats_timer {
            if arm {
                cx.timer_at("statistics", Instant::now() + Duration::from_secs(2));
            } else {
                cx.cancel_timer("statistics");
            }
            self.stats_timer = arm;
        }
    }
}

#[test]
fn silent_active_transfers_keep_sampling_but_idle_only_backfills_once() {
    let mut ui = Desktop {
        online: true,
        ..Default::default()
    };
    ui.jobs.push(json!({"state":"downloading"}));
    assert!(ui.history_due());
    ui.jobs[0] = json!({"state":"completed","torrent":{"seeding":true}});
    assert!(!ui.history_due());
    ui.jobs[0]["torrent"]["uploadRate"] = json!(8);
    assert!(ui.history_due());
    ui.jobs.clear();
    assert!(!ui.history_due());
    let now = Instant::now();
    assert!(!ui.resume_history(now));
    assert!(!ui.resume_history(now + Duration::from_secs(6)));
    ui.graph_suspended = Some(now);
    ui.suspend_graph();
    assert!(ui.resume_history(now + Duration::from_secs(6)));
    assert!(!ui.resume_history(now + Duration::from_secs(16)));
    assert!(!ui.history_due());
}

#[test]
fn hidden_statistics_pause_and_resume_without_duplicate_reads() {
    let mut ui = Desktop {
        online: true,
        ..Default::default()
    };
    ui.command("statistics");
    assert!(!ui.stats_due(false, true));
    assert!(ui.stats_due(true, false));
    assert!(!ui.stats_due(true, false));
    ui.pending
        .insert("old".into(), ("statistics.get".into(), None));
    assert!(!ui.stats_due(true, true));
    ui.pending.clear();
    assert!(ui.stats_due(true, true));
    ui.key_focus = "info.close".into();
    ui.refresh_stats(true, true);
    assert_eq!(ui.key_focus, "info.close");
    ui.info.close();
    assert!(!ui.stats_due(true, true));
}
