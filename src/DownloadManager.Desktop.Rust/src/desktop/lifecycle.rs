use super::*;
use crate::activation::{
    self,
    payload::{self, Intent},
};
use std::collections::VecDeque;
use std::time::Instant;

struct Queued {
    intent: Intent,
    expires: Instant,
}

impl From<Intent> for Queued {
    fn from(intent: Intent) -> Self {
        Self {
            intent,
            expires: Instant::now() + completion::ACTIVATION_TTL,
        }
    }
}

impl Queued {
    fn automatic(&self) -> bool {
        matches!(self.intent, Intent::Job(..) | Intent::Package(..))
    }
}

fn requested_server(intent: &Intent) -> Option<&str> {
    match intent {
        Intent::Job(_, server) | Intent::ManualJob(_, server) | Intent::Package(_, server) => {
            server.as_deref()
        }
        _ => None,
    }
}

fn save_bytes(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    if path.metadata().is_ok_and(|m| m.len() == data.len() as u64)
        && std::fs::read(path).is_ok_and(|old| old == data)
    {
        return Ok(());
    }
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.create_new(true).write(true).open(&temp)?;
    let result = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[derive(Default)]
pub(super) struct Lifecycle {
    #[cfg(any(windows, unix))]
    events: Option<activation::events::Events>,
    queue: VecDeque<Queued>,
    root: Option<std::path::PathBuf>,
    close_completely: Option<bool>,
    pub(super) close_after_discard: bool,
    pub(super) exiting: bool,
    pub(super) exit_pending: bool,
    pub(super) header: String,
    pub(super) completion_prefs: Value,
    pub(super) local_theme: Option<bool>,
    seen: Option<String>,
    had_layout: bool,
    news_timer: bool,
}

impl Desktop {
    pub fn launch() -> std::io::Result<Option<Self>> {
        let mut desktop = Self::default();
        #[cfg(any(windows, unix))]
        {
            let args = std::env::args_os()
                .skip(1)
                .map(|arg| {
                    arg.into_string()
                        .map_err(|_| std::io::ErrorKind::InvalidInput)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let intent = payload::parse(&args).map_err(std::io::Error::other)?;
            let root = activation::root()?;
            let events = activation::events::Events::acquire()?;
            activation::events::ensure_host();
            if !events.owner() {
                let code = match intent {
                    Intent::Show => 0,
                    Intent::Settings => 1,
                    Intent::Updates => 3,
                    _ => {
                        payload::enqueue(&root, &intent)?;
                        2
                    }
                };
                events.signal(code)?;
                return Ok(None);
            }
            desktop.lifecycle.events = Some(events);
            desktop.lifecycle.root = Some(root);
            desktop.restore_view();
            desktop.lifecycle.queue.push_back(intent.into());
            desktop.receive_activation(0);
        }
        Ok(Some(desktop))
    }
    pub(super) fn listen(&mut self, cx: &mut Cx<'_, Update>) {
        if let Some(root) = &self.lifecycle.root {
            let path = root.join("rust-window-placement");
            if path.metadata().is_ok_and(|m| m.len() <= 16384)
                && let Ok(value) = std::fs::read_to_string(path)
            {
                cx.restore_place(&value);
            }
        }
        #[cfg(any(windows, unix))]
        if let Some(events) = self.lifecycle.events.as_mut() {
            let proxy = cx.proxy();
            if events
                .listen(move |code, ack| {
                    proxy.send(Update::Activate(code, ack));
                })
                .is_err()
            {
                self.notice = "Could not listen for requests from the tray.".into();
            }
        }
    }
    pub(super) fn receive_activation(&mut self, code: usize) {
        match code {
            1 => self.lifecycle.queue.push_back(Intent::Settings.into()),
            3 => self.lifecycle.queue.push_back(Intent::Updates.into()),
            _ => {}
        }
        if let Some(root) = &self.lifecycle.root {
            self.lifecycle
                .queue
                .extend(payload::drain(root).into_iter().map(Queued::from));
        }
    }
    pub(super) fn save_window(&mut self, cx: &Cx<'_, Update>) {
        if let Some(root) = &self.lifecycle.root
            && let Some(place) = mdshared_ui::window_state::capture(cx.window())
            && save_bytes(
                &root.join("rust-window-placement"),
                place.to_setting().as_bytes(),
            )
            .is_err()
        {
            self.notice = "Could not save the window position.".into();
        }
        self.save_view();
    }
    fn defer_window_close(&mut self) -> bool {
        // Hiding preserves the mounted Scheduler and its pending requests.
        self.defer_options_close()
            || (self.lifecycle.close_completely != Some(false)
                && self.screens.queues.defer_window_close())
    }
    pub(super) fn close_window(&mut self, cx: &mut Cx<'_, Update>) {
        self.lifecycle.close_after_discard = false;
        if self.defer_window_close() {
            cx.request_redraw_all();
            return;
        }
        self.cancel_hidden_cleanup();
        self.hide_telemetry();
        self.save_window(cx);
        if self.lifecycle.close_completely == Some(false) {
            self.suspend_graph();
            if let Some(f) = &mut self.floating {
                f.visibility(true);
            }
            cx.hide_window()
        } else {
            cx.exit()
        }
    }
    // Confirmations run without a window context. Consume the request once,
    // before dispatching another activation, and recheck the current screen.
    pub(super) fn finish_window_close(&mut self, cx: &mut Cx<'_, Update>) -> bool {
        if !std::mem::take(&mut self.lifecycle.close_after_discard) {
            return false;
        }
        self.close_window(cx);
        true
    }
    fn view_path(&self) -> Option<std::path::PathBuf> {
        let id = self.managed.current_id().unwrap_or("local");
        if id != "local" && (id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit())) {
            return None;
        }
        Some(
            self.lifecycle
                .root
                .as_ref()?
                .join(format!("rust-layout-{id}.json")),
        )
    }
    pub(super) fn restore_view(&mut self) {
        self.folded = ["all", "unf", "tor"]
            .map(str::to_owned)
            .into_iter()
            .collect();
        let Some(path) = self.view_path() else { return };
        if !path.metadata().is_ok_and(|m| m.len() <= 1024 * 1024) {
            return;
        }
        let Some(saved) = std::fs::read(path)
            .ok()
            .and_then(|s| serde_json::from_slice::<Value>(&s).ok())
        else {
            return;
        };
        if !self.managed.remote() {
            self.lifecycle.had_layout = true;
            self.lifecycle.seen = saved["seenVersion"].as_str().map(str::to_owned);
        }
        self.browser.restore(saved["extensionHintDone"] == true);
        self.screens.sites.restore_local_navigation(&saved, "");
        self.screens
            .provider
            .table
            .restore_layout(&saved["providerTable"]);
        if self.list.restore_layout(&saved["table"]) {
            self.graph = saved["graph"] == true;
            self.acrylic = saved["acrylic"] == true;
            self.graph_summary = self.graph && saved["graphSummary"] == true;
            self.compact = saved["compact"] == true;
            self.list.dense = saved["denseRows"] == true;
            self.hide_inspector = saved["hideInspector"] == true;
            self.folded = saved["folded"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .take(128)
                .map(str::to_owned)
                .collect();
        }
    }
    pub(super) fn save_view(&mut self) {
        let Some(path) = self.view_path() else { return };
        let write = || -> std::io::Result<()> {
            let mut prefs = json!({"extensionHintDone":self.browser.done(),"table":self.list.layout(),"providerTable":self.screens.provider.table.layout(),"graph":self.graph,
                "graphSummary":self.graph_summary,"acrylic":self.acrylic,"compact":self.compact,"denseRows":self.list.dense,"folded":self.folded,"hideInspector":self.hide_inspector});
            self.screens.sites.save_local_navigation(&mut prefs);
            if !self.managed.remote() {
                prefs["seenVersion"] = json!(self.lifecycle.seen);
            }
            let data = serde_json::to_vec(&prefs)?;
            save_bytes(&path, &data)
        };
        if write().is_err() {
            self.notice = "Could not save the list layout.".into();
        }
    }
    pub(super) fn show_news(&mut self, cx: &mut Cx<'_, Update>) {
        if self.managed.remote() || !self.online || self.lifecycle.root.is_none() {
            return;
        }
        let can_show = cx.focused() && self.lifecycle.queue.is_empty() && !self.finish_blocked();
        if let Some(marker) = self.info.startup(
            self.lifecycle.seen.as_deref(),
            self.lifecycle.had_layout || !self.jobs.is_empty(),
            can_show,
        ) {
            self.lifecycle.seen = Some(marker);
            self.save_view();
        } else if self.info.awaiting_accounts() && !self.lifecycle.news_timer {
            self.lifecycle.news_timer = true;
            cx.timer_at(
                "desktop.news",
                Instant::now() + std::time::Duration::from_secs(3),
            );
        }
    }
    pub(super) fn pending_write(&self) -> bool {
        if self.lifecycle.exit_pending {
            return true;
        }
        // Unknown commands must settle too. Only discard read-only refreshes.
        self.pending.values().any(|(kind, _)| {
            !matches!(
                kind.as_str(),
                "jobs.query"
                    | "job.connections"
                    | "job.segments"
                    | "speed.history"
                    | "settings.get"
                    | "host.status"
                    | "archive.list"
                    | "sites.list"
                    | "sites.transfer.list"
                    | "remote.list"
                    | "remote.item.list"
                    | "torrent.network"
                    | "torrent.files"
                    | "torrent.peers"
                    | "torrent.trackers"
                    | "torrent.pieces"
                    | "torrent.options"
                    | "torrent.details"
                    | "torrent.watch"
            )
        })
    }
    pub(super) fn remote_failed(&mut self) {
        self.finishes.disconnected();
        if let Some(id) = self.managed.current_id() {
            self.lifecycle
                .queue
                .retain(|item| item.automatic() || requested_server(&item.intent) != Some(id));
        }
    }
    pub(super) fn activation_waiting(&self) -> bool {
        !self.lifecycle.queue.is_empty() || self.finishes.waiting()
    }

    pub(super) fn dispatch_activation(&mut self) {
        if self.lifecycle.close_after_discard {
            return;
        }
        let now = Instant::now();
        self.finishes.expire(now);
        self.lifecycle
            .queue
            .retain(|item| !item.automatic() || now < item.expires);
        if !self.managed.remote() && self.online {
            self.lifecycle.close_completely = self.settings["closeWindowCompletely"].as_bool();
        }
        if self.updates.visible() && !self.managed.remote() {
            self.lifecycle
                .queue
                .retain(|item| !matches!(item.intent, Intent::Updates | Intent::Progress));
        }
        while self.activation_waiting() {
            if self.managed.ui.visible()
                || self.add.is_some()
                || self.screens.covers_inspector()
                || self.overlay.visible()
                || self.archive.visible()
                || self.archive.inline()
                || self.info.visible()
                || self.notice_modal()
                || self.updates.visible()
                || self.inspector_write.is_some()
                || self.limit.is_some()
                || !self.bulk_pending.is_empty()
                || self.pending_write()
            {
                return;
            }
            let Some(item) = self.lifecycle.queue.front() else {
                if self.online {
                    self.retry_finishes();
                }
                return;
            };
            let next = &item.intent;
            if item.automatic() && self.online && self.finish_blocked() {
                return;
            }
            let target = match next {
                Intent::Show => {
                    self.lifecycle.queue.pop_front();
                    continue;
                }
                Intent::Torrents(_, false) => self.managed.current_id(),
                _ => requested_server(next),
            };
            if target != self.managed.current_id() {
                if self.server_switch_blocked_except_options() {
                    return;
                }
                let id = target.map(str::to_owned);
                if !self.activate_host(id.as_deref()) {
                    self.lifecycle.queue.pop_front();
                    self.notice =
                        "The requested server isn’t available. Open Servers to check the pairing."
                            .into();
                }
                return;
            }
            if !self.online {
                if self.disconnected && item.automatic() {
                    let Queued { intent, expires } = self.lifecycle.queue.pop_front().unwrap();
                    match intent {
                        Intent::Job(id, _) => self.finishes.defer(id, false, expires),
                        Intent::Package(id, _) => self.finishes.defer(id, true, expires),
                        _ => unreachable!(),
                    }
                    continue;
                }
                if self.disconnected && requested_server(next).is_some() {
                    self.lifecycle.queue.pop_front();
                    self.notice =
                        "That server is disconnected. Reconnect before opening its downloads."
                            .into();
                    continue;
                }
                return;
            }
            let Queued { intent, expires } = self.lifecycle.queue.pop_front().unwrap();
            match intent {
                Intent::Settings => self.command("options"),
                Intent::Updates => self.command("update"),
                Intent::Progress => self.command("update-progress"),
                Intent::Torrents(mut inputs, local) => {
                    if inputs.len() > 100 {
                        self.lifecycle
                            .queue
                            .push_front(Intent::Torrents(inputs.split_off(100), local).into());
                    }
                    self.intake("torrent-add", &inputs.join("\n"))
                }
                Intent::ManualJob(id, _) | Intent::ShowJob(id) => self.reveal_job(&id),
                Intent::Job(id, _) => {
                    if !self.try_finish(&id, false, false, expires) {
                        self.reveal_job(&id);
                    }
                }
                Intent::Package(id, _) => {
                    if self.try_finish(&id, true, false, expires) {
                        continue;
                    }
                    if let Some(only) = self
                        .list
                        .groups
                        .iter()
                        .find(|g| g["id"] == id)
                        .and_then(|g| g["jobIds"].as_array())
                        .filter(|ids| ids.len() == 1)
                        .and_then(|ids| ids[0].as_str())
                        .map(str::to_owned)
                    {
                        self.reveal_job(&only);
                        continue;
                    }
                    self.search("");
                    self.filter("all");
                    self.hide_inspector = false;
                    self.command(&format!("package:{id}"));
                    if self.list.package.as_deref() != Some(id.as_str()) {
                        self.notice = "That package is no longer on this host.".into();
                    } else {
                        self.list.move_focus(&self.jobs, 0, false);
                        self.sync_row_focus();
                    }
                }
                Intent::Show => {}
            }
        }
    }
    pub(super) fn reveal_job(&mut self, id: &str) {
        self.search("");
        self.filter("all");
        self.hide_inspector = false;
        self.select(id);
        if self.list.focus.as_deref() != Some(id) {
            let parent = self
                .list
                .groups
                .iter()
                .find(|g| {
                    g["jobIds"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v == id))
                })
                .and_then(|g| g["id"].as_str())
                .map(str::to_owned);
            if let Some(group) = parent {
                self.command(&format!("expand:{group}"));
                self.select(id);
            }
        }
        if self.list.focus.as_deref() != Some(id) {
            self.notice = "That download is no longer on this host.".into();
        } else {
            self.list.move_focus(&self.jobs, 0, false);
            self.sync_row_focus();
        }
    }
}

#[test]
fn show_and_manual_select_but_only_automatic_opens_once_per_finish() {
    let mut ui = Desktop::default();
    ui.lifecycle
        .queue
        .push_back(Intent::Job("a".into(), None).into());
    ui.dispatch_activation();
    assert_eq!(ui.lifecycle.queue.len(), 1);
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[{"id":"a","state":"completed","fileName":"a.zip",
            "completedAt":"2026-12-15T10:00:00Z"}],"settings":{"showCompletionDialog":true}}),
    });
    ui.dispatch_activation();
    assert!(ui.screens.covers_inspector());
    ui.lifecycle
        .queue
        .push_back(Intent::Job("a".into(), None).into());
    ui.dispatch_activation();
    assert_eq!(ui.lifecycle.queue.len(), 1);
    ui.screens = Default::default();
    ui.dispatch_activation();
    assert!(!ui.screens.covers_inspector());
    assert!(ui.lifecycle.queue.is_empty());
    ui.jobs[0]["completedAt"] = json!("2026-12-15T11:00:00Z");
    for intent in [
        Intent::ManualJob("a".into(), None),
        Intent::ShowJob("a".into()),
    ] {
        ui.search("does-not-match");
        ui.key_focus = "row:previous".into();
        ui.lifecycle.queue.push_back(intent.into());
        ui.dispatch_activation();
        assert_eq!(ui.list.focus.as_deref(), Some("a"));
        assert_eq!(ui.key_focus, "row:a");
        assert!(!ui.screens.covers_inspector());
    }
    ui.lifecycle
        .queue
        .push_back(Intent::Job("a".into(), None).into());
    ui.dispatch_activation();
    assert!(ui.screens.covers_inspector());
}

#[test]
fn only_pending_automatic_launch_opens_on_a_later_event_once() {
    for (intent, automatic) in [
        (Intent::Job("a".into(), None), true),
        (Intent::ManualJob("a".into(), None), false),
        (Intent::ShowJob("a".into()), false),
    ] {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({"hostKind":"windows"}),
            snapshot: json!({"jobs":[{"id":"a","state":"downloading","fileName":"a.zip"}],
                "settings":{"showCompletionDialog":true}}),
        });
        ui.lifecycle.queue.push_back(intent.clone().into());
        ui.lifecycle.queue.push_back(intent.clone().into());
        ui.dispatch_activation();
        assert!(!ui.screens.covers_inspector());
        assert_eq!(ui.finishes.waiting(), automatic);
        let event = json!({"type":"job.event","payload":{"eventType":"completed",
            "job":{"id":"a","state":"completed","fileName":"a.zip","completedAt":"2026-12-15T10:00:00Z"}}});
        ui.apply(Update::Events(vec![event.clone()]));
        ui.dispatch_activation();
        assert_eq!(ui.screens.covers_inspector(), automatic);
        ui.screens = Default::default();
        ui.apply(Update::Events(vec![event]));
        ui.lifecycle.queue.push_back(intent.into());
        ui.dispatch_activation();
        assert!(!ui.screens.covers_inspector());
        assert!(!ui.finishes.waiting());
    }
}

#[test]
fn scheduler_exit_only_follows_discard_of_the_window_prompt() {
    let mut ui = scheduler_draft();
    ui.lifecycle.close_completely = Some(false);
    assert!(!ui.defer_window_close());
    ui.lifecycle.close_completely = Some(true);
    assert!(ui.defer_window_close());
    assert!(ui.defer_window_close());
    ui.command("queue.cancel");
    ui.command("queue.discard");
    assert!(ui.screens.queues.visible() && !ui.lifecycle.close_after_discard);
    ui.command("queue.cancel");
    assert!(ui.defer_window_close());
    ui.command("queue.discard");
    assert!(!ui.screens.queues.visible() && !ui.lifecycle.close_after_discard);

    let mut ui = scheduler_draft();
    assert!(ui.defer_window_close());
    ui.command("queue.discard");
    assert!(ui.lifecycle.close_after_discard && !ui.screens.queues.visible());
    assert!(!ui.defer_window_close());
}

#[cfg(test)]
fn scheduler_draft() -> Desktop {
    let mut ui = Desktop {
        online: true,
        ..Default::default()
    };
    ui.screens.queues.open(
        "scheduler",
        &json!({"capabilities":["settings","queueIdentity","settingsCompareAndSwap"]}),
        &json!({"revision":1,"defaultQueueId":7,"schedules":[],"queues":[
            {"id":7,"generation":"01010101-0000-4000-8000-000000000001","name":"Main","maxConcurrentDownloads":2}
        ]}),
        &[],
    );
    ui.command("queue.newSchedule");
    ui
}

#[test]
fn busy_scheduler_does_not_arm_exit_or_discard_on_failure() {
    let mut ui = scheduler_draft();
    assert_eq!(
        ui.screens.queues.action("queue.save").unwrap().0,
        "settings.update"
    );
    assert!(ui.defer_window_close());
    ui.screens
        .queues
        .reply("settings.result", &json!({"ok":false,"error":"Conflict"}));
    ui.command("queue.discard");
    assert!(ui.screens.queues.visible() && !ui.lifecycle.close_after_discard);
    assert!(ui.defer_window_close());
    ui.command("queue.cancel");
    assert!(ui.screens.queues.action("queue.save").is_some());
}

#[test]
fn updater_activation_waits_for_a_safe_host_switch_and_survives_the_switch() {
    let mut ui = Desktop::default();
    ui.managed_seed_for_test();
    assert!(ui.activate_host(Some("unavailable")));
    ui.cancel_job = Some(json!({"id":"reviewed"}));
    ui.lifecycle.queue.push_back(Intent::Progress.into());
    ui.dispatch_activation();
    assert!(ui.managed.remote());
    assert_eq!(ui.cancel_job.as_ref().unwrap()["id"], "reviewed");
    assert_eq!(ui.lifecycle.queue.len(), 1);
    ui.cancel_job = None;
    ui.dispatch_activation();
    assert!(!ui.managed.remote());
    assert_eq!(ui.lifecycle.queue.len(), 1);
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["updater"]}),
        snapshot: json!({"jobs":[],"settings":{}}),
    });
    ui.dispatch_activation();
    assert!(ui.lifecycle.queue.is_empty() && ui.updates.visible());
}

#[test]
fn automatic_launch_waits_for_input_and_edits_without_changing_focus() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[{"id":"a","state":"completed","fileName":"a.zip"}],
            "settings":{"showCompletionDialog":true}}),
    });
    ui.search("writing");
    ui.searching = true;
    ui.key_focus = "search".into();
    ui.lifecycle
        .queue
        .push_back(Intent::Job("a".into(), None).into());
    ui.dispatch_activation();
    assert!(ui.searching);
    assert_eq!(ui.key_focus, "search");
    assert!(!ui.screens.covers_inspector());
    ui.searching = false;
    ui.file_search = true;
    ui.dispatch_activation();
    assert!(!ui.screens.covers_inspector());
    ui.file_search = false;
    ui.pressed = Some("row:a".into());
    ui.dispatch_activation();
    assert!(!ui.screens.covers_inspector());
    ui.pressed = None;
    ui.inspector_write = Some("editing".into());
    ui.dispatch_activation();
    assert!(!ui.screens.covers_inspector());
    ui.inspector_write = None;
    ui.dispatch_activation();
    assert!(ui.screens.covers_inspector());
}

#[test]
fn missing_job_survives_disconnect_and_waits_for_safe_input_after_reconnect() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[],"settings":{"showCompletionDialog":true}}),
    });
    ui.lifecycle
        .queue
        .push_back(Intent::Job("a".into(), None).into());
    ui.dispatch_activation();
    assert!(ui.finishes.waiting());
    assert!(ui.notice.is_empty());
    ui.apply(Update::Offline);
    ui.jobs = vec![json!({"id":"a","state":"completed"})];
    ui.dispatch_activation();
    ui.show_next_finish();
    assert!(!ui.screens.covers_inspector());
    assert!(ui.finishes.waiting());
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[{"id":"a","state":"completed"}],
            "settings":{"showCompletionDialog":true}}),
    });
    ui.searching = true;
    ui.dispatch_activation();
    assert!(!ui.screens.covers_inspector());
    ui.searching = false;
    ui.dispatch_activation();
    assert!(ui.screens.covers_inspector());
    assert!(!ui.finishes.waiting());
}

#[test]
fn queued_and_deferred_launches_share_one_expiry_even_while_offline() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[{"id":"a","state":"downloading"}],
            "settings":{"showCompletionDialog":true}}),
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    for intent in [
        Intent::Job("a".into(), None),
        Intent::Job("missing".into(), None),
        Intent::Package("p".into(), None),
    ] {
        ui.lifecycle.queue.push_back(Queued {
            intent,
            expires: deadline,
        });
    }
    ui.dispatch_activation();
    assert!(ui.finishes.waiting());
    ui.apply(Update::Offline);
    ui.finishes.expire(deadline);
    assert!(!ui.finishes.waiting());
    ui.lifecycle.queue.push_back(Queued {
        intent: Intent::Job("a".into(), None),
        expires: Instant::now(),
    });
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[{"id":"a","state":"completed"}],
            "settings":{"showCompletionDialog":true}}),
    });
    ui.dispatch_activation();
    assert!(ui.lifecycle.queue.is_empty());
    assert!(!ui.screens.covers_inspector());
}

#[test]
fn activation_waits_for_writes_and_retires_an_unreachable_target() {
    let mut ui = Desktop::default();
    ui.pending
        .insert("delete".into(), ("job.remove".into(), None));
    ui.lifecycle
        .queue
        .push_back(Intent::Job("download".into(), Some("unavailable".into())).into());
    ui.dispatch_activation();
    assert!(ui.pending_write());
    assert_eq!(ui.lifecycle.queue.len(), 1);
    ui.pending.clear();
    ui.managed_seed_for_test();
    ui.dispatch_activation();
    assert_eq!(ui.managed.current_id(), Some("unavailable"));
    ui.apply(Update::Offline);
    ui.lifecycle
        .queue
        .push_back(Intent::Job("later".into(), Some("unavailable".into())).into());
    ui.dispatch_activation();
    assert!(ui.lifecycle.queue.is_empty());
    assert!(ui.finishes.waiting());
    ui.command("local");
    ui.dispatch_activation();
    assert!(!ui.managed.remote());
    assert!(!ui.finishes.waiting());
    assert!(ui.lifecycle.queue.is_empty());
}

#[test]
fn large_activation_is_split_before_review() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["torrents"]}),
        snapshot: json!({"jobs":[]}),
    });
    ui.lifecycle.queue.push_back(
        Intent::Torrents(
            (0..101)
                .map(|n| format!("magnet:?xt=urn:btih:{n:040x}"))
                .collect(),
            true,
        )
        .into(),
    );
    ui.dispatch_activation();
    assert!(ui.screens.in_intake());
    assert!(
        matches!(ui.lifecycle.queue.front().map(|item| &item.intent),Some(Intent::Torrents(v,true)) if v.len()==1)
    );
}

#[cfg(unix)]
#[test]
fn unix_activation_delivers_magnet_and_queued_file_to_separate_reviews() {
    let mut ui = Desktop::default();
    let root = std::env::temp_dir().join(format!("inbound-{}", uuid::Uuid::new_v4()));
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap();
    ui.lifecycle.root = Some(root.clone());
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    let parse = |s: &str| payload::parse(&["--open-torrent".into(), s.into()]).unwrap();
    ui.lifecycle.queue.push_back(parse(magnet).into());
    ui.dispatch_activation();
    assert!(!ui.screens.in_intake());
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"linux","capabilities":["torrents"]}),
        snapshot: json!({"jobs":[]}),
    });
    ui.dispatch_activation();
    assert_eq!(ui.screens.intake.review_text(), magnet);
    payload::enqueue(
        &root,
        &parse("file:///tmp/In%20bound%20%C3%A7%2520.torrent"),
    )
    .unwrap();
    ui.receive_activation(2);
    ui.dispatch_activation();
    assert_eq!(ui.screens.intake.review_text(), magnet);
    assert_eq!(ui.lifecycle.queue.len(), 1);
    ui.screens.intake = Default::default();
    ui.dispatch_activation();
    assert_eq!(
        ui.screens.intake.review_text(),
        "/tmp/In bound ç%20.torrent"
    );
    assert!(ui.lifecycle.queue.is_empty());
    assert!(payload::drain(&root).is_empty());
    std::fs::remove_dir_all(root).unwrap();
}
