use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Tools,
    Maintenance,
    Options,
    Queue,
    Properties,
    Intake,
    Provider,
    Sites,
}
use Page::*;
type Request = Option<(String, Value)>;

#[derive(Default)]
pub(super) struct Screens {
    tools: crate::job_tools::JobTools,
    maintenance: crate::maintenance::Maintenance,
    pub(super) options: crate::options::Options,
    pub(super) local_options: Option<Client>,
    local_pending: Option<String>,
    pub(super) queues: crate::queues::Queues,
    properties: crate::properties::Properties,
    pub(super) intake: crate::intake::Intake,
    pub(super) provider: crate::provider::Provider,
    pub(super) sites: crate::sites::Sites,
    // A late result belongs to the instance that issued it, even if another
    // dialog uses the same command (notably settings.result and folderPicked).
    generation: u64,
    requests: HashMap<String, (Page, u64)>,
    refresh: HashMap<String, Value>,
    local_timer: bool,
    firewall_timer: bool,
}

impl Screens {
    pub(super) fn open_package(
        &mut self,
        group: &Value,
        jobs: &[Value],
        settings: &Value,
        hello: &Value,
    ) -> bool {
        if self.page().is_some() {
            return false;
        }
        self.generation += 1;
        self.properties
            .open_package_for(group, jobs, settings, hello);
        true
    }
    pub(super) fn covers_inspector(&self) -> bool {
        self.page().is_some()
    }
    pub(super) fn open_finish(&mut self, job: &Value, settings: &Value, hello: &Value) -> bool {
        if self.page().is_some() {
            return false;
        }
        self.generation += 1;
        self.properties.open_for("completion", job, settings, hello);
        true
    }
    pub(super) fn in_intake(&self) -> bool {
        self.intake.visible()
    }
    fn page(&self) -> Option<Page> {
        if self.tools.visible() {
            Some(Tools)
        } else if self.maintenance.visible() {
            Some(Maintenance)
        } else if self.options.visible() {
            Some(Options)
        } else if self.queues.visible() {
            Some(Queue)
        } else if self.properties.visible() {
            Some(Properties)
        } else if self.intake.visible() {
            Some(Intake)
        } else if self.provider.visible() {
            Some(Provider)
        } else if self.sites.visible() {
            Some(Sites)
        } else {
            None
        }
    }
    fn modal(&self) -> bool {
        match self.page() {
            None => false,
            Some(Provider) => self.provider.modal(),
            Some(Sites) => self.sites.modal(),
            _ => true,
        }
    }
    pub(super) fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        area: Rect,
        dark: bool,
        hits: &mut Vec<(Rect, String)>,
    ) {
        let Some(page) = self.page() else { return };
        if self.modal() {
            hits.clear()
        } else {
            hits.retain(|(r, _)| !area.contains(r.cx(), r.cy()));
        }
        let mut hit = |r, id: &str| hits.push((r, id.to_string()));
        if matches!(
            page,
            Options | Queue | Properties | Intake | Tools | Maintenance
        ) || page == Provider && self.provider.showing_hosters()
        {
            p.fill_a(bounds, [0; 3], if dark { 0.54 } else { 0.28 });
        }
        match page {
            Tools => self.tools.draw(p, bounds, dark, &mut hit),
            Maintenance => self.maintenance.draw(p, bounds, dark, &mut hit),
            Options => self.options.draw(p, bounds, dark, &mut hit),
            Queue => self.queues.draw(p, bounds, dark, &mut hit),
            Properties => self.properties.draw(p, bounds, dark, &mut hit),
            Intake => self.intake.draw(p, bounds, dark, &mut hit),
            Provider => self.provider.draw(
                p,
                if self.provider.showing_hosters() {
                    bounds
                } else {
                    area
                },
                dark,
                &mut hit,
            ),
            Sites => self.sites.draw_workspace(p, area, bounds, dark, &mut hit),
        }
    }
    pub(super) fn schedule_local(&mut self, cx: &mut Cx<'_, Update>) {
        if self.page() == Some(Sites)
            && let Some(at) = self.sites.retry_at()
        {
            cx.timer_at("sites.retry", at);
        }
        if self.options.firewall_running() && !self.firewall_timer {
            self.firewall_timer = true;
            cx.timer_at(
                "options.firewall",
                std::time::Instant::now() + std::time::Duration::from_millis(150),
            );
        }
        if self.page() == Some(Sites)
            && let Some(at) = self.sites.oauth_deadline()
        {
            cx.timer_at("sites.oauth", at);
        }
        if !self.local_timer
            && ((self.page() == Some(Sites) && self.sites.local_pending())
                || self.sites.recycle_pending())
        {
            self.local_timer = true;
            cx.timer_at(
                "sites.localListing",
                std::time::Instant::now() + std::time::Duration::from_millis(50),
            );
        }
    }
    pub(super) fn timer(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        if name == "sites.oauth" && self.page() == Some(Sites) {
            self.sites.oauth_tick(std::time::Instant::now());
            cx.request_redraw_all();
        }
        if name == "sites.localListing" {
            self.local_timer = false;
            if self.page() != Some(Sites) && self.sites.recycle_pending() && self.sites.poll_local()
            {
                cx.request_redraw_all();
            }
        }
        match self.page() {
            Some(Tools) => self.tools.timer(cx, name),
            Some(Maintenance) => self.maintenance.timer(cx, name),
            Some(Options) => self.options.timer(cx, name),
            Some(Queue) => self.queues.timer(cx, name),
            Some(Properties) => self.properties.timer(cx, name),
            Some(Intake) => self.intake.timer(cx, name),
            Some(Sites) => self.sites.timer(cx, name),
            _ => {}
        }
        self.schedule_local(cx);
    }
    pub(super) fn caret(&self) -> Option<Rect> {
        match self.page()? {
            Tools => self.tools.caret(),
            Maintenance => self.maintenance.caret(),
            Options => self.options.caret(),
            Queue => self.queues.caret(),
            Properties => self.properties.caret(),
            Intake => self.intake.caret(),
            Provider => self.provider.caret(),
            Sites => self.sites.caret(),
        }
    }
    fn deliver(&mut self, page: Page, kind: &str, body: &Value) {
        match page {
            Tools => self.tools.reply(kind, body),
            Maintenance => self.maintenance.reply(kind, body),
            Options => self.options.reply(kind, body),
            Queue => self.queues.reply(kind, body),
            Properties => self.properties.reply(kind, body),
            Intake => self.intake.reply(kind, body),
            Provider => self.provider.reply(kind, body),
            Sites => self.sites.reply(kind, body),
        }
    }
    fn next(&mut self, page: Page) -> Request {
        match page {
            Tools => self.tools.take_request(),
            Maintenance => self.maintenance.take_request(),
            Options => self.options.take_request(),
            Queue => self.queues.take_command(),
            Properties => {
                let id = self.properties.take_action()?;
                self.properties.action(&id)
            }
            Intake => self.intake.action("intake.next"),
            Provider => self.provider.action("provider.next"),
            Sites => self.sites.next_command(),
        }
    }
}

impl Desktop {
    pub(super) fn firewall_tick(&mut self, cx: &mut Cx<'_, Update>) {
        self.screens.firewall_timer = false;
        if self.screens.page() == Some(Options) {
            let req = self.screens.options.poll_firewall();
            self.issue(Options, req);
            self.screens.schedule_local(cx);
            cx.request_redraw_all();
        }
    }
    pub(super) fn reconnect_options(&mut self) {
        if self.screens.page() == Some(Queue) {
            self.screens
                .queues
                .resume(&self.hello, &self.settings, &self.jobs);
            return;
        }
        if self.screens.page() != Some(Options) {
            return;
        }
        self.screens.options.server_online(true);
        self.screens
            .options
            .reply("settings.changed", &self.settings);
        if !self.managed.remote() {
            self.screens.options.status_reconnected();
            self.screens.options.set_extension_status(&self.host_status);
            let req = self.screens.options.take_request();
            self.issue(Options, req);
        }
    }
    // Never route this PC's settings through a selected server, including when
    // its own Host is temporarily unavailable. Its replies have a separate ID
    // namespace and cannot update the selected server's cached settings.
    pub(super) fn local_options_update(&mut self, generation: u64, msg: Update) {
        if generation != self.screens.generation
            || !self.managed.remote()
            || self.screens.page() != Some(Options)
        {
            return;
        }
        match msg {
            Update::Retire(ack) => {
                self.local_options_update(generation, Update::Offline);
                let _ = ack.send(());
            }
            Update::Ready { hello, snapshot } if snapshot["settings"].is_object() => {
                self.cache_completion_preferences(&snapshot["settings"]);
                self.screens
                    .options
                    .attach_local(&hello, &snapshot["settings"]);
                let req = self.screens.options.take_request();
                self.issue(Options, req);
            }
            Update::Events(events) => {
                for event in events {
                    self.screens.options.local_status_push(
                        event["type"].as_str().unwrap_or_default(),
                        &event["payload"],
                    );
                    if event["type"] == "settings.changed" && event["payload"].is_object() {
                        self.cache_completion_preferences(&event["payload"]);
                        self.screens
                            .options
                            .attach_local(&Value::Null, &event["payload"]);
                    }
                }
            }
            Update::Reply(reply)
                if self.screens.local_pending.is_some()
                    && self.screens.local_pending.as_deref() == reply["replyTo"].as_str() =>
            {
                self.screens.local_pending = None;
                let kind = reply["type"].as_str().unwrap_or("error");
                if kind == "settings.result" && reply["payload"]["ok"] == true {
                    self.apply_local_theme(&reply["payload"]["settings"]);
                }
                self.screens.options.correlated(
                    true,
                    if matches!(kind, "host.actionResult" | "protocol.error") {
                        "error"
                    } else {
                        kind
                    },
                    &reply["payload"],
                );
                let req = self.screens.options.take_request();
                self.issue(Options, req);
            }
            Update::Offline => {
                self.screens.options.disconnect_local();
                if self.screens.local_pending.take().is_some() {
                    self.screens.options.correlated(true,
                    "error",
                    &json!({"error":"This PC disconnected. Check its settings before retrying."}),
                );
                }
            }
            _ => {}
        }
        if !self.screens.options.visible() {
            self.screens.local_options = None;
        }
    }
    fn check_completion_removal(&self, body: &Value) -> Result<(), &'static str> {
        if !self.online || !self.supports("removeSelectionGuard") {
            return Err("Connect to a Host that can verify the reviewed selection.");
        }
        let reviewed = &body["expectedJobs"][0];
        if ["jobId", "fileName", "finalFilePath"].iter().all(|key| {
            reviewed[*key]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
        }) && self.jobs.iter().any(|job| {
            job["state"] == "completed"
                && job["id"] == reviewed["jobId"]
                && job["fileName"] == reviewed["fileName"]
                && job["finalFilePath"] == reviewed["finalFilePath"]
        }) {
            Ok(())
        } else {
            Err("The completed download changed. Reopen it from the list.")
        }
    }

    fn issue(&mut self, page: Page, req: Request) {
        // Both direct actions and asynchronous save continuations end here.
        if page == Options
            && let Some(dense) = self.screens.options.applied_density.take()
        {
            let first = self.list.scroll_y / self.list.row_height();
            self.list.dense = dense;
            self.list.scroll_y = first * self.list.row_height();
            self.save_view();
        }
        if page == Tools
            && let Some(source) = self.screens.tools.take_review()
        {
            if self.online
                && self.supports("remote")
                && self.provider_configured != Some(false)
                && self.jobs.iter().any(|j| {
                    j["id"] == source["id"]
                        && j["url"] == source["url"]
                        && j["destinationDirectory"] == source["destinationDirectory"]
                        && j["state"] == source["state"]
                        && j["addressHidden"] != true
                        && j["isRemote"] != true
                        && j["remoteSource"].is_null()
                        && j["torrent"].is_null()
                })
            {
                self.open_add(source["url"].as_str());
                if self
                    .add
                    .as_mut()
                    .is_some_and(|add| add.redownload_destination(&source))
                {
                    return;
                }
                self.add = None;
            }
            self.notice = "Cannot review this download. Refresh and check its address.".into();
            return;
        }
        if page == Options && !self.screens.options.visible() {
            self.screens.local_options = None;
            self.resume_intake();
        }
        let Some((mut kind, mut body)) = req else {
            return;
        };
        if page == Properties
            && kind == "job.remove"
            && let Err(error) = self.check_completion_removal(&body)
        {
            self.screens.deliver(page, "error", &json!({"error":error}));
            return;
        }
        if page == Options && self.managed.remote() && self.screens.options.command_is_local() {
            if self.screens.local_pending.is_some() {
                self.screens.local_pending = None;
                self.screens.options.correlated(true,"error",&json!({"error":"Overlapping local requests. Check This PC’s settings before retrying."}));
                return;
            }
            self.screens.local_pending = self
                .screens
                .local_options
                .as_ref()
                .and_then(|c| c.send(&kind, body, true));
            if self.screens.local_pending.is_none() {
                self.screens.options.correlated(
                    true,
                    "error",
                    &json!({"error":"Could not send the request to This PC."}),
                );
            }
            return;
        }
        if self.client.is_none() {
            return;
        }
        // Older Hosts can change recent URLs and folders without advancing CAS.
        // Re-read before replacing just the fields owned by these two forms.
        let draft = if kind == "settings.update" && matches!(page, Queue | Properties) {
            kind = "settings.get".into();
            Some(std::mem::replace(&mut body, json!({})))
        } else {
            None
        };
        let slow = kind.starts_with("remote.")
            || (kind.starts_with("sites.") && kind != "sites.device.close")
            || matches!(
                kind.as_str(),
                "host.pickFolder" | "torrent.inspect" | "job.refreshUrl"
            );
        let from_job = if page == Intake {
            match self
                .screens
                .intake
                .resolve_job_input(&self.jobs, &kind, &mut body)
            {
                Ok(resolved) => resolved,
                Err(()) => {
                    self.screens.deliver(page,"error",&json!({"ok":false,"error":"The completed download changed. Reopen it from the list."}));
                    return;
                }
            }
        } else {
            false
        };
        let file = page == Intake && !from_job && self.managed.remote() && file_input(&kind, &body);
        let wire = if file { "desktop.file" } else { &kind };
        if file {
            body =
                json!({"command":kind,"session":self.screens.generation.to_string(),"body":body});
        }
        if self.online
            && let Some(id) = self.send(wire, body, slow || file)
        {
            if page == Sites && kind == "sites.device.read" {
                self.screens.sites.track_read(&id);
            }
            if page == Sites && kind == "sites.count" {
                self.screens.sites.track_count(&id);
            }
            if page == Intake {
                self.screens.intake.track_request(&id);
            }
            if file {
                self.pending.insert(id.clone(), (kind.clone(), None));
            }
            if let Some(draft) = draft {
                self.screens.refresh.insert(id.clone(), draft);
            }
            self.screens
                .requests
                .insert(id, (page, self.screens.generation));
        } else if page == Sites && kind == "sites.here" {
            self.screens.sites.here_reply("error", &Value::Null);
        } else {
            self.screens.deliver(
                page,
                if page == Provider { &kind } else { "error" },
                &json!({"ok":false,"error":"Request not sent. Check the connection."}),
            );
            if self.online
                && page == Sites
                && kind.starts_with("sites.device.")
                && kind != "sites.device.close"
            {
                let close = self.screens.sites.take_device_close();
                self.issue(Sites, close);
            }
        }
    }
    pub(super) fn screen_response(&mut self, msg: &Value, command: &str) -> bool {
        let id = msg["replyTo"].as_str().unwrap_or_default();
        let Some((page, generation)) = self.screens.requests.remove(id) else {
            return false;
        };
        let draft = self.screens.refresh.remove(id);
        if self.screens.generation != generation || self.screens.page() != Some(page) {
            return true;
        }
        if page == Intake && !self.screens.intake.current_request(id) {
            return true;
        }
        let body = &msg["payload"];
        let mut kind = msg["type"].as_str().unwrap_or("error");
        if page == Intake {
            self.watch_added(command, kind, body);
        }
        // Cancellation retires the slow read and closes on the other lane.
        // Its late chunk must never consume the close or another transfer.
        if page == Sites && command == "sites.device.read" && !self.screens.sites.current_read(id) {
            return true;
        }
        if page == Sites && command == "sites.count" && !self.screens.sites.current_count(id) {
            return true;
        }
        if page == Sites && command == "sites.here" {
            self.screens.sites.here_reply(kind, body);
            let req = self.screens.next(page);
            self.issue(page, req);
            return true;
        }
        if kind == "remote.account.result" && body["accounts"].is_array() {
            self.provider_accounts(body, false);
            self.server_notice.reply(kind, body);
        }
        if page == Intake && matches!(kind, "protocol.error" | "host.actionResult" | "error") {
            self.screens.deliver(page, command, &Value::Null);
            return true;
        }
        if let Some(draft) = draft {
            let mut error =
                "Settings changed or could not be refreshed. Reopen before saving.".to_string();
            if kind == "settings.result"
                && body["ok"] == true
                && let Some(request) = (if page == Queue {
                    self.screens
                        .queues
                        .checked_settings(&draft, &body["settings"])
                        .inspect_err(|reason| error.clone_from(reason))
                        .ok()
                } else {
                    rebase(page, &draft, &body["settings"])
                })
                && let Some(id) = self.send("settings.update", request, false)
            {
                self.screens.requests.insert(id, (page, generation));
            } else {
                self.screens.deliver(page, "error", &json!({"error":error}));
            }
            return true;
        }
        if matches!(kind, "protocol.error" | "host.actionResult") && body["ok"] != true {
            kind = if page == Provider { command } else { "error" };
        }
        if kind == "settings.result"
            && body["ok"] == true
            && body["settings"].is_object()
            && body["settings"]["revision"].as_u64() >= self.settings["revision"].as_u64()
        {
            if !self.managed.remote() {
                self.apply_local_theme(&body["settings"]);
            }
            self.settings = body["settings"].clone();
            self.refresh();
        }
        if page == Options {
            self.screens.options.correlated(false, kind, body);
            if !self.screens.options.visible() {
                self.screens.local_options = None;
                self.resume_intake();
            }
        } else {
            if page == Sites
                && command == "sites.signIn"
                && kind == "sites.signInResult"
                && !self.managed.remote()
                && self.client.is_some()
            {
                self.screens
                    .sites
                    .set_oauth_launcher(mdshared_ui::platform::open_url);
            }
            self.screens.deliver(page, kind, body);
        }
        if page == Sites && kind == "error" && command.starts_with("sites.device.") {
            let close = self.screens.sites.take_device_close();
            self.issue(Sites, close);
            return true;
        }
        if page == Provider && matches!(command, "remote.item.get" | "remote.deleteRemote") {
            self.torbox_count = self.screens.provider.catalog_count();
        }
        if page == Provider
            && let Some(added) = self.screens.provider.take_added()
        {
            self.provider_added = Some(added);
            self.active = "all".into();
            self.notice.clear();
            self.refresh();
            self.send("remote.list", json!({}), true);
        }
        if (kind != "error" || page == Options) && self.screens.page() == Some(page) {
            let req = self.screens.next(page);
            self.issue(page, req);
        }
        true
    }
    pub(super) fn screen_event(&mut self, kind: &str, body: &Value) {
        if kind == "sites.transfer.changed" && self.screens.page() != Some(Sites) {
            self.screens.sites.reply(kind, body);
            return;
        }
        if !self.managed.remote() {
            self.screens.options.local_status_push(kind, body);
        }
        let Some(page) = self.screens.page() else {
            return;
        };
        if page == Queue && kind == "settings.changed" {
            self.screens.queues.live_settings(body);
            return;
        }
        let push = match page {
            Queue => matches!(kind, "job.event" | "jobs.snapshot"),
            Options => matches!(kind, "settings.changed" | "extensions.seen"),
            Properties => matches!(kind, "settings.changed" | "groups.changed"),
            Sites => matches!(kind, "sites.changed" | "sites.transfer.changed"),
            Provider => matches!(
                kind,
                "settings.changed"
                    | "remote.changed"
                    | "remote.listResult"
                    | "job.event"
                    | "jobs.snapshot"
                    | "groups.changed"
            ),
            Intake | Tools | Maintenance => false,
        };
        let fixture = self.client.is_none()
            && match page {
                Sites => {
                    matches!(
                        kind,
                        "sites.status"
                            | "sites.result"
                            | "sites.transfer.result"
                            | "folders.browseResult"
                    ) || kind.starts_with("sites.") && kind.ends_with("Result")
                }
                _ => {
                    kind.ends_with("Result")
                        || kind.ends_with(".result")
                        || matches!(kind, "host.folderPicked" | "webui.status" | "sites.status")
                }
            };
        if push || fixture {
            self.screens.deliver(page, kind, body);
            if page == Sites && push && self.client.is_some() {
                let req = self.screens.next(Sites);
                self.issue(Sites, req);
            }
            if self.client.is_none()
                && !matches!(kind, "job.event" | "settings.changed" | "remote.changed")
            {
                let _ = self.screens.next(page);
            }
        }
    }
    pub(super) fn disconnect_screens(&mut self) {
        // Retain only confirmed local work across a lost connection, even under another page.
        let page_before_disconnect = self.screens.page();
        self.screens.sites.leave_host();
        if page_before_disconnect == Some(Options) && self.managed.remote() {
            self.screens.options.server_online(false);
            if self.screens.local_pending.is_none() {
                self.screens.options.reply(
                    "error",
                    &json!({"error":"Server disconnected. Verify any pending changes."}),
                );
            }
            self.screens.requests.clear();
            let refresh = self.screens.options.take_request();
            self.issue(Options, refresh);
            return;
        }
        if self.screens.page() == Some(Queue) {
            let reading =
                self.screens.refresh.keys().any(|id| {
                    self.screens.requests.get(id) == Some(&(Queue, self.screens.generation))
                });
            self.screens.queues.suspend(reading);
        } else if let Some(page) = page_before_disconnect {
            self.screens.deliver(page,"error",&json!({"ok":false,"error":"Connection lost. Verify the result before repeating the action."}));
            if page != Options {
                let mut prefs = json!({});
                self.screens.sites.save_local_navigation(&mut prefs);
                let table = std::mem::take(&mut self.screens.provider.table);
                self.screens = Screens {
                    sites: std::mem::take(&mut self.screens.sites),
                    ..Default::default()
                };
                self.screens.provider.table = table;
                self.screens.sites.restore_local_navigation(&prefs, "");
            }
        }
        self.screens.requests.clear();
        self.screens.refresh.clear();
        self.screens.generation += 1;
    }
    pub fn intake(&mut self, id: &str, input: &str) {
        if !self.online || self.screens.modal() {
            return;
        }
        self.overlay.close();
        self.screens.generation += 1;
        let req = self
            .screens
            .intake
            .open(id, input, &self.settings, &self.hello);
        self.issue(Intake, req);
    }
    fn show_provider_entry(&mut self, id: &str) {
        let targets = crate::provider::list_targets(id, &self.provider, &self.list.groups);
        if let Some(job) = targets
            .iter()
            .find(|key| self.jobs.iter().any(|j| j["id"] == **key))
        {
            self.reveal_job(job);
        } else {
            self.search("");
            self.filter("waitTB");
            if let Some(index) = self.list.provider.iter().position(|j| j["id"] == id) {
                self.list.scroll_y = index as f32 * self.list.row_height();
                self.select_shell_row(&format!("provider:{id}"), Mods::default());
            } else {
                self.notice =
                    "Waiting for the updated provider list. Try Show again after it refreshes."
                        .into();
            }
        }
    }
    pub(super) fn resume_intake(&mut self) {
        if self.screens.intake.visible() && !self.managed.remote() {
            self.screens
                .intake
                .resume_options(&self.settings, &self.hello);
        }
    }
    pub(super) fn screen_action(&mut self, id: &str) -> bool {
        if self.add.is_some() && !self.screens.intake.visible() {
            return false;
        }
        if let Some(page) = self.screens.page() {
            if page == Sites && self.screens.sites.oauth_closing() && id != "sites.next" {
                self.notice = "Finishing sign-in cancellation…".into();
                return true;
            }
            if page == Intake && id == "intake.options" {
                if self.online
                    && !self.managed.remote()
                    && self.hello["hostKind"] != "server"
                    && self.screens.intake.can_open_options()
                {
                    self.screens.generation += 1;
                    self.screens
                        .options
                        .open(&self.hello, &self.settings, false);
                    self.screens.options.dense_rows = self.list.dense;
                    self.screens.options.saved_density = self.list.dense;
                    self.screens.options.set_extension_status(&self.host_status);
                    self.screens.options.show_torrents();
                }
                return true;
            }
            let command = match page {
                Tools if id.starts_with("jt.") => self.screens.tools.action(id),
                Maintenance if id.starts_with("maintenance.") => {
                    self.screens.maintenance.action(id)
                }
                Options if id.starts_with("options.") => self.screens.options.action(id),
                Properties if id.starts_with("properties.") => self.screens.properties.action(id),
                Intake if id.starts_with("intake.") => self.screens.intake.action(id),
                Queue if id.starts_with("queue.") => self.screens.queues.action(id),
                Provider if id.starts_with("provider.") => self.screens.provider.action(id),
                Sites if id.starts_with("sites.") => self.screens.sites.action(id),
                _ if self.screens.modal() => return true,
                _ => {
                    if id.starts_with("nav:")
                        || matches!(
                            id,
                            "remotes"
                                | "torbox"
                                | "torbox-hosters"
                                | "options"
                                | "scheduler"
                                | "queues"
                                | "sites-add"
                        )
                    {
                        let mut prefs = json!({});
                        self.screens.sites.save_local_navigation(&mut prefs);
                        self.screens.sites.leave_workspace();
                        self.screens.sites.restore_local_navigation(&prefs, "");
                        self.screens.provider.close();
                        self.screens.generation += 1;
                        return self.screen_action(id);
                    }
                    return false;
                }
            };
            self.issue(page, command);
            if page == Intake
                && let Some(job) = self.screens.intake.take_show_job()
            {
                if self.add.is_some() {
                    self.add_action("add.cancel");
                }
                self.reveal_job(&job);
                return true;
            }
            if page == Provider
                && let Some(id) = self.screens.provider.take_show_job()
            {
                self.screens.provider.close();
                self.show_provider_entry(&id);
                return true;
            }
            if self.screens.page().is_none() && matches!(page, Provider | Sites) {
                self.active = "all".into();
                self.refresh();
            }
            return true;
        }
        if !self.online && !(id == "options" && self.managed.remote()) {
            return false;
        }
        if id.starts_with("added.") {
            if let Some(added) = self.provider_added.take() {
                match id {
                    "added.show" => {
                        self.show_provider_entry(&added.job_id);
                        self.provider_added = Some(added);
                    }
                    "added.back" => {
                        self.screen_action(&added.back());
                    }
                    _ => {}
                }
            }
            return true;
        }
        let id = id.strip_prefix("nav:").unwrap_or(id);
        if id == "catalog.show" {
            let ids = self.list.selected.iter().cloned().collect::<Vec<_>>();
            if let Some(key) = crate::provider::catalog_job(&ids, &self.provider, &self.list.groups)
            {
                return self.screen_action(&format!("provider:{key}"));
            }
            self.notice = "This item is no longer in the provider list.".into();
            self.overlay.close();
            return true;
        }
        let (page, command) = match id {
            "clean-orphans" | "export-list" | "import-list" if !self.managed.remote() => (
                Maintenance,
                self.screens
                    .maintenance
                    .open(id, &self.hello, &self.settings, &self.jobs),
            ),
            "moveRename" | "redownload" | "group" | "ungroup" | "renamePackage"
            | "changeCategory" | "priority" | "assignQueue" | "detachQueue" => {
                if !matches!(id, "moveRename" | "redownload") && self.pending_write() {
                    self.overlay.close();
                    self.notice = "Wait for pending changes to finish, then try again.".into();
                    return true;
                }
                let selected: Vec<_> = self
                    .visible()
                    .iter()
                    .filter(|j| {
                        j["id"]
                            .as_str()
                            .is_some_and(|v| self.list.selected.contains(v))
                    })
                    .cloned()
                    .collect();
                let request = self.screens.tools.open(
                    id,
                    &self.hello,
                    &self.settings,
                    &selected,
                    &self.list.groups,
                    self.list.selected_row_count(),
                );
                if id == "redownload"
                    && self.supports("remote")
                    && self.provider_configured != Some(false)
                    && let [job] = selected.as_slice()
                {
                    self.screens.tools.offer_routes(job);
                }
                (Tools, request)
            }
            "options" => {
                self.screens.options.open(
                    &self.hello,
                    &self.settings,
                    self.managed.remote() || self.hello["hostKind"] == "server",
                );
                self.screens.options.dense_rows = self.list.dense;
                self.screens.options.saved_density = self.list.dense;
                self.screens.options.set_extension_status(&self.host_status);
                if !self.online {
                    self.screens.options.server_online(false);
                }
                (Options, None)
            }
            "inspector.queue" => {
                let Some(job) = self
                    .detail_id()
                    .and_then(|key| self.jobs.iter().find(|j| j["id"] == key))
                else {
                    return true;
                };
                if !self.online
                    || !self.supports("settings")
                    || super::queue_menu::waiting_note(&self.settings, job).is_none()
                {
                    return true;
                }
                let target = job["queueId"].clone();
                self.screens
                    .queues
                    .open("queues", &self.hello, &self.settings, &self.jobs);
                self.screens.queues.focus_queue(&target);
                (Queue, None)
            }
            "scheduler" | "queues" => (
                Queue,
                self.screens
                    .queues
                    .open(id, &self.hello, &self.settings, &self.jobs),
            ),
            "properties" | "inspector.properties" | "inspector.refreshUrl" | "completion" => {
                let Some(target) = self.detail_id() else {
                    return true;
                };
                let Some(job) = self.jobs.iter().find(|j| j["id"] == target) else {
                    return true;
                };
                let request = self.screens.properties.open_for(
                    id.trim_start_matches("inspector."),
                    job,
                    &self.settings,
                    &self.hello,
                );
                self.screens.properties.set_groups(&self.list.groups);
                (Properties, request)
            }
            _ if id.starts_with("refreshUrl:") => {
                let Some(job) = self.jobs.iter().find(|j| j["id"] == id[11..]) else {
                    return true;
                };
                (
                    Properties,
                    self.screens.properties.open_for(
                        "refreshUrl",
                        job,
                        &self.settings,
                        &self.hello,
                    ),
                )
            }
            _ if matches!(id, "torbox" | "torbox-hosters") || id.starts_with("provider:") => {
                if !self.supports("remote") {
                    return true;
                }
                let mut hello = self.hello.clone();
                hello["settings"] = self.settings.clone();
                let command = self.screens.provider.open(id, &hello, &self.provider);
                self.screens
                    .provider
                    .reply("jobs.snapshot", &json!({"jobs":self.jobs}));
                self.screens
                    .provider
                    .reply("groups.changed", &json!(self.list.groups));
                (Provider, command)
            }
            "torrent.openJob" => {
                let Some(job) = self.jobs.iter().find(|j| {
                    self.list.selected.len() == 1
                        && self.list.focus.as_deref() == j["id"].as_str()
                        && crate::intake::opens_as_torrent(j)
                }) else {
                    return true;
                };
                (
                    Intake,
                    self.screens
                        .intake
                        .open_as_torrent(job, &self.settings, &self.hello),
                )
            }
            "torrent-add" | "container-import" => {
                self.intake(id, "");
                return true;
            }
            _ if matches!(
                id,
                "sites-home" | "remotes" | "sites-add" | "sites-transfers"
            ) || id.starts_with("remote:") =>
            {
                let mut prefs = json!({});
                self.screens.sites.save_local_navigation(&mut prefs);
                let downloads = if self.managed.remote() {
                    ""
                } else {
                    self.settings["defaultDownloadDirectory"]
                        .as_str()
                        .unwrap_or_default()
                };
                self.screens
                    .sites
                    .restore_local_navigation(&prefs, downloads);
                self.startup_transfers = None;
                (
                    Sites,
                    self.screens.sites.open(
                        if id == "remotes" { "sites-home" } else { id },
                        &self.hello,
                        &self.sites,
                    ),
                )
            }
            _ => return false,
        };
        self.overlay.close();
        self.screens.generation += 1;
        if page == Options
            && self.managed.remote()
            && let (Some(notify), Ok(path)) =
                (self.managed.notify.clone(), crate::ipc::local_pipe())
        {
            let epoch = self.managed.epoch;
            let generation = self.screens.generation;
            self.screens.local_options = Some(Client::connect(path, move |msg| {
                notify(Update::LocalOptions(epoch, generation, Box::new(msg)));
            }));
        }
        self.issue(page, command);
        true
    }
    pub(super) fn options_shortcut(&mut self, ch: char, shift: bool) -> bool {
        self.screens.options.cancel_scroll();
        match (ch, shift) {
            ('k', false) => self.command("palette"),
            ('0', false) => self.command("local"),
            ('1'..='9', false) => self.command(&format!("server.number:{ch}")),
            ('o', true) => self.command("server"),
            _ => return false,
        }
        true
    }

    pub(super) fn screen_input(&mut self, cx: &mut Cx<'_, Update>, event: &Event) -> bool {
        if self.overlay.visible()
            || self.info.visible()
            || self.notice_modal()
            || self.archive.visible()
            || self.updates.visible()
        {
            return false;
        }
        let Some(page) = self.screens.page() else {
            return false;
        };
        if self.add.is_some() && !self.screens.intake.visible() {
            return false;
        }
        if page == Options
            && let Event::Key(k) = event
            && k.mods.ctrl
            && !k.mods.alt
            && !k.repeat
            && let Some(KeyName::Char(ch)) = k.name
            && self.options_shortcut(ch, k.mods.shift)
        {
            cx.request_redraw_all();
            return true;
        }
        if let Event::FilesDropped(drop) = event {
            if page == Sites {
                self.screens.sites.explorer_drop(
                    &drop.paths,
                    drop.at,
                    self.online,
                    self.managed.remote(),
                );
                cx.request_redraw_all();
            }
            return true;
        }
        if page == Queue
            && let Some(id) = self.screens.queues.confirmation_action(event)
        {
            self.command(id);
            cx.request_redraw_all();
            return true;
        }
        let (handled, cancel) = match page {
            Tools => (self.screens.tools.event(cx, event), "jt.cancel"),
            Maintenance => (
                self.screens.maintenance.event(cx, event),
                "maintenance.close",
            ),
            Options => (self.screens.options.event(cx, event), "options.cancel"),
            Properties => (
                self.screens.properties.event(cx, event),
                "properties.cancel",
            ),
            Queue => (self.screens.queues.event(cx, event), "queue.cancel"),
            Intake => (
                self.screens.intake.source_menu_event(cx, event)
                    || self.screens.intake.event(cx, event),
                "intake.cancel",
            ),
            Provider => (self.screens.provider.input(cx, event), "provider.cancel"),
            Sites => (
                self.screens.sites.transfer_event(event) || self.screens.sites.event(cx, event),
                "sites.cancel",
            ),
        };
        if handled {
            if page == Sites && matches!(event, Event::Release { .. }) {
                self.pressed = None;
            }
            if page == Options
                && let Some(action) = self.screens.options.take_action()
            {
                self.command(&action);
                cx.request_redraw_all();
                return true;
            }
            let req = self.screens.next(page);
            self.issue(page, req);
        } else {
            match event {
                Event::Key(k) if k.name == Some(KeyName::Escape) => self.command(cancel),
                Event::Key(k)
                    if page == Provider
                        && self.screens.provider.page_shortcuts()
                        && !k.repeat
                        && !k.mods.ctrl
                        && !k.mods.alt
                        && !k.mods.shift
                        && matches!(k.name, Some(KeyName::Char('i' | 'g'))) =>
                {
                    self.command(if k.name == Some(KeyName::Char('i')) {
                        "inspector"
                    } else {
                        "speed"
                    });
                }
                Event::Key(k) if page == Provider && k.name == Some(KeyName::F(5)) => {
                    self.command("provider.refresh")
                }
                Event::Wheel { dy, .. } if page == Provider => self.screens.provider.scroll(-*dy),
                Event::Key(_) | Event::Wheel { .. } | Event::Text(_) | Event::FileDropped(_) => {}
                _ => return false,
            }
        }
        cx.request_redraw_all();
        true
    }
}

fn file_input(kind: &str, body: &Value) -> bool {
    let key = match kind {
        "torrent.inspect" | "torrent.add" | "remote.add" => "input",
        "remote.classify" => "text",
        "remote.container.preview" | "remote.container.sendToJd" => return true,
        _ => return false,
    };
    !body[key].as_str().is_some_and(|s| {
        s.get(..8)
            .is_some_and(|v| v.eq_ignore_ascii_case("magnet:?"))
    })
}

#[test]
fn redownload_review_rechecks_the_original_link_before_opening_add() {
    let mut d = Desktop {
        online: true,
        active: "all".into(),
        hello: json!({"capabilities":["jobs","remote"],"hostKind":"windows"}),
        provider_configured: Some(true),
        settings: json!({}),
        ..Default::default()
    };
    d.jobs.push(
        json!({"id":"a","url":"https://example.org/test.zip","state":"completed",
        "destinationDirectory":"C:/original","fileName":"test.zip"}),
    );
    d.list.selected.insert("a".into());
    d.list.focus = Some("a".into());
    d.command("redownload");
    d.jobs[0]["url"] = json!("https://example.org/changed.zip");
    d.command("jt.routes");
    assert!(d.add.is_none());
    d.command("redownload");
    d.command("jt.routes");
    assert!(d.add_text_matches("https://example.org/changed.zip"));
    assert!(d.add.as_mut().unwrap().action("add.next").is_none());
    assert!(d.pending.is_empty());
}

#[test]
fn stale_selection_commands_cannot_open_over_a_pending_write() {
    let mut ui = Desktop {
        online: true,
        ..Default::default()
    };
    ui.pending
        .insert("pending".into(), ("job.update".into(), None));
    for command in [
        "group",
        "ungroup",
        "renamePackage",
        "changeCategory",
        "priority",
        "assignQueue",
        "detachQueue",
    ] {
        assert!(ui.screen_action(command));
        assert!(!ui.screens.tools.visible());
        assert!(ui.notice.contains("pending changes"));
    }
    ui.pending
        .insert("pending".into(), ("jobs.query".into(), None));
    assert!(ui.screen_action("priority"));
    assert!(ui.screens.tools.visible());
}

#[test]
fn completion_removal_requires_current_file_and_guard_capability() {
    let mut d = Desktop::default();
    let job = json!({"id":"a","state":"completed","fileName":"a.zip","finalFilePath":"C:/a.zip"});
    d.online = true;
    d.jobs.push(job.clone());
    d.screens.properties.open("completion", &job, &Value::Null);
    d.screens.properties.action("properties.delete");
    let req = d.screens.properties.action("properties.confirm");
    assert!(
        d.check_completion_removal(&req.as_ref().unwrap().1)
            .is_err()
    );
    d.issue(Properties, req);
    d.hello = json!({"capabilities":["removeSelectionGuard"]});
    for field in ["id", "fileName", "finalFilePath", "state"] {
        d.jobs[0][field] = json!("changed");
        let req = d.screens.properties.action("properties.confirm");
        assert!(
            d.check_completion_removal(&req.as_ref().unwrap().1)
                .is_err()
        );
        d.issue(Properties, req);
        d.jobs[0] = job.clone();
    }
    let (_, body) = d.screens.properties.action("properties.confirm").unwrap();
    assert!(d.check_completion_removal(&body).is_ok());
    d.jobs.clear();
    assert!(d.check_completion_removal(&body).is_err());
}

#[test]
fn density_follows_a_successful_theme_save_without_going_to_the_host() {
    let mut ui = Desktop::default();
    let settings = json!({"revision":1,"theme":"Light"});
    let o = &mut ui.screens.options;
    o.open(
        &json!({"hostKind":"windows","capabilities":["settings","settingsCompareAndSwap"]}),
        &settings,
        false,
    );
    o.action("options.density");
    o.action("options.choose:theme:Dark");
    assert_eq!(o.action("options.ok").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok":true,"settings":settings}));
    let body = o.take_request().unwrap().1;
    assert_eq!(body["settings"]["theme"], "Dark");
    assert!(body["settings"].get("denseRows").is_none());
    o.reply(
        "settings.result",
        &json!({"ok":true,"settings":{"theme":"Dark","revision":2}}),
    );
    let follow = o.take_request();
    assert!(!o.visible());
    ui.issue(Options, follow);
    assert!(ui.list.dense);
}

#[test]
fn managed_options_reject_wrong_connection_and_generation_before_loading_local_controls() {
    let mut d = Desktop::default();
    d.managed_seed_for_test();
    d.activate_host(Some("unavailable"));
    let hello = json!({"capabilities":["settings","settingsCompareAndSwap"]});
    let ready = |rev| Update::Ready {
        hello: hello.clone(),
        snapshot: json!({"jobs":[],"settings":{"revision":rev,"launchAtStartup":false}}),
    };
    d.apply(ready(55));
    d.command("options");
    let epoch = d.managed.epoch;
    let generation = d.screens.generation;
    let edit = |s: &mut Screens| {
        s.options.action("options.page:0");
        s.options.action("options.toggle:launchAtStartup");
        s.options.action("options.apply")
    };
    d.apply(Update::LocalOptions(
        epoch - 1,
        generation,
        Box::new(ready(111)),
    ));
    d.apply(Update::LocalOptions(
        epoch,
        generation + 1,
        Box::new(ready(222)),
    ));
    assert!(edit(&mut d.screens).is_none());
    d.apply(Update::LocalOptions(epoch, generation, Box::new(ready(9))));
    assert_eq!(edit(&mut d.screens).unwrap().0, "settings.get");
    assert!(d.screens.options.command_is_local());
    d.screens.local_pending = Some("local".into());
    let response = |id| {
        Update::Reply(
            json!({"replyTo":id,"type":"settings.result","payload":{"ok":true,"settings":{"revision":9,"launchAtStartup":false}}}),
        )
    };
    d.apply(response("local"));
    d.apply(Update::LocalOptions(
        epoch,
        generation,
        Box::new(response("wrong")),
    ));
    assert_eq!(d.screens.local_pending.as_deref(), Some("local"));
    d.apply(Update::LocalOptions(
        epoch,
        generation,
        Box::new(response("local")),
    ));
    assert!(d.screens.local_pending.is_none());
    assert_eq!(d.settings["revision"], 55);
    assert!(d.pending.is_empty());
}

fn rebase(page: Page, draft: &Value, fresh: &Value) -> Option<Value> {
    let rev = fresh["revision"].as_u64()?;
    if draft["expectedRevision"] != rev || draft["settings"]["revision"] != rev {
        return None;
    }
    let mut settings = fresh.clone();
    match page {
        Properties => {
            settings["showCompletionDialog"] =
                json!(draft["settings"]["showCompletionDialog"].as_bool()?)
        }
        _ => return None,
    }
    Some(json!({"settings":settings,"expectedRevision":rev}))
}

#[test]
fn properties_refresh_retains_new_history() {
    let fresh = json!({"revision":5,"recentUrls":["new"],"queues":[{"id":1,"generation":"new"}]});
    let draft = json!({"expectedRevision":5,"settings":{"revision":5,"recentUrls":[],"showCompletionDialog":false,"queues":[{"id":1,"generation":"old"}]}});
    let write = rebase(Properties, &draft, &fresh).unwrap();
    assert_eq!(write["settings"]["recentUrls"], fresh["recentUrls"]);
    assert_eq!(write["settings"]["showCompletionDialog"], false);
}
