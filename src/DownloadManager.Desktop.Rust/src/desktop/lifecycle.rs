use super::*;
use crate::activation::{
    self,
    payload::{self, Intent},
};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Lifecycle {
    #[cfg(windows)]
    events: Option<activation::events::Events>,
    queue: VecDeque<Intent>,
    root: Option<std::path::PathBuf>,
    close_completely: Option<bool>,
    pub(super) exiting: bool,
    pub(super) header: String,
}

impl Desktop {
    pub fn launch() -> std::io::Result<Option<Self>> {
        let mut desktop = Self::default();
        #[cfg(windows)]
        {
            let args = std::env::args().skip(1).collect::<Vec<_>>();
            let intent = payload::parse(&args).map_err(std::io::Error::other)?;
            let root = activation::root()?;
            let events = activation::events::Events::acquire()?;
            let _ = activation::events::ensure_host();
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
            desktop.lifecycle.queue.push_back(intent);
            desktop.receive_activation(0);
        }
        Ok(Some(desktop))
    }
    pub(super) fn listen(&mut self, cx: &mut Cx<'_, Update>) {
        #[cfg(windows)]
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
            1 => self.lifecycle.queue.push_back(Intent::Settings),
            3 => self.lifecycle.queue.push_back(Intent::Updates),
            _ => {}
        }
        if let Some(root) = &self.lifecycle.root {
            self.lifecycle.queue.extend(payload::drain(root));
        }
    }
    pub(super) fn close_window(&mut self, cx: &mut Cx<'_, Update>) {
        self.save_view();
        if self.lifecycle.close_completely == Some(false) {
            cx.hide_window()
        } else {
            cx.exit()
        }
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
        if self.list.restore_layout(&saved["table"]) {
            self.graph = saved["graph"] == true;
            self.compact = saved["compact"] == true;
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
        use std::io::Write;
        let Some(path) = self.view_path() else { return };
        let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap())?;
            let data = serde_json::to_vec(&json!({"table":self.list.layout(),"graph":self.graph,
                "compact":self.compact,"folded":self.folded,"hideInspector":self.hide_inspector}))?;
            if std::fs::read(&path).is_ok_and(|old| old == data) {
                return Ok(());
            }
            let mut file = std::fs::File::create_new(&temp)?;
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp, &path)
        };
        if write().is_err() {
            let _ = std::fs::remove_file(temp);
            self.notice = "Could not save the list layout.".into();
        }
    }
    pub(super) fn pending_write(&self) -> bool {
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
                    | "remote.list"
                    | "remote.item.list"
                    | "torrent.network"
                    | "torrent.files"
                    | "torrent.peers"
                    | "torrent.trackers"
                    | "torrent.pieces"
                    | "torrent.options.get"
            )
        })
    }
    pub(super) fn remote_failed(&mut self) {
        if let Some(id) = self.managed.current_id() {
            self.lifecycle.queue.retain(|intent|!matches!(intent,Intent::Job(_,Some(target))|Intent::Package(_,Some(target)) if target==id));
        }
    }
    pub(super) fn dispatch_activation(&mut self) {
        if !self.managed.remote() && self.online {
            self.lifecycle.close_completely = self.settings["closeWindowCompletely"].as_bool();
        }
        while !self.lifecycle.queue.is_empty() {
            if self.managed.ui.visible()
                || self.add.is_some()
                || self.screens.covers_inspector()
                || self.overlay.visible()
                || self.archive.visible()
                || self.archive.inline()
                || self.info.visible()
                || self.updates.visible()
                || self.inspector_write.is_some()
                || self.limit.is_some()
                || !self.bulk_pending.is_empty()
                || self.pending_write()
            {
                return;
            }
            let next = self.lifecycle.queue.front().unwrap();
            let target = match next {
                Intent::Show => {
                    self.lifecycle.queue.pop_front();
                    continue;
                }
                Intent::Job(_, server) | Intent::Package(_, server) => server.as_deref(),
                Intent::Torrents(_, false) => self.managed.current_id(),
                _ => None,
            };
            if target != self.managed.current_id() {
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
                if self.disconnected
                    && target.is_some()
                    && matches!(next, Intent::Job(..) | Intent::Package(..))
                {
                    self.lifecycle.queue.pop_front();
                    self.notice =
                        "That server is disconnected. Reconnect before opening its downloads."
                            .into();
                    continue;
                }
                return;
            }
            match self.lifecycle.queue.pop_front().unwrap() {
                Intent::Settings => self.command("options"),
                Intent::Updates | Intent::Progress => self.command("update"),
                Intent::Torrents(mut inputs, local) => {
                    if inputs.len() > 100 {
                        self.lifecycle
                            .queue
                            .push_front(Intent::Torrents(inputs.split_off(100), local));
                    }
                    self.intake("torrent-add", &inputs.join("\n"))
                }
                Intent::Job(id, _) => self.reveal_job(&id),
                Intent::Package(id, _) => {
                    self.search("");
                    self.filter("all");
                    self.hide_inspector = false;
                    self.command(&format!("package:{id}"));
                    if self.list.package.as_deref() != Some(id.as_str()) {
                        self.notice = "That package is no longer on this host.".into();
                    } else {
                        self.list.move_focus(&self.jobs, 0, false);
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
        }
    }
}

#[test]
fn activation_waits_for_writes_and_retires_an_unreachable_target() {
    let mut ui = Desktop::default();
    ui.pending
        .insert("delete".into(), ("job.remove".into(), None));
    ui.lifecycle
        .queue
        .push_back(Intent::Job("download".into(), Some("unavailable".into())));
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
        .push_back(Intent::Job("later".into(), Some("unavailable".into())));
    ui.dispatch_activation();
    assert!(ui.lifecycle.queue.is_empty());
    ui.command("local");
    ui.dispatch_activation();
    assert!(!ui.managed.remote());
    assert!(ui.lifecycle.queue.is_empty());
}

#[test]
fn large_activation_is_split_before_review() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["torrents"]}),
        snapshot: json!({"jobs":[]}),
    });
    ui.lifecycle.queue.push_back(Intent::Torrents(
        (0..101)
            .map(|n| format!("magnet:?xt=urn:btih:{n:040x}"))
            .collect(),
        true,
    ));
    ui.dispatch_activation();
    assert!(ui.screens.in_intake());
    assert!(matches!(ui.lifecycle.queue.front(),Some(Intent::Torrents(v,true)) if v.len()==1));
}
