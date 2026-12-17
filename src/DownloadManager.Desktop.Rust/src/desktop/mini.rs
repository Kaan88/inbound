use super::*;
use crate::floating::{Action, Command, Floating};
impl Desktop {
    pub(super) fn mini_target(&self) -> Option<&str> {
        if !self.online
            || self.list.has_package_selection()
            || !self.list.provider_selected.is_empty()
            || self.list.selected.len() != 1
        {
            return None;
        }
        self.detail_id().filter(|id| {
            self.list.selected.contains(*id) && self.visible().iter().any(|j| j["id"] == *id)
        })
    }
    fn mini_command(&self, job: &Value) -> Command {
        let enabled = self.online
            && self.supports("jobs")
            && !self.pending_write()
            && !self.lifecycle.exit_pending;
        Command::for_job(job, enabled, enabled && self.shell_file_allowed(job, false))
    }
    pub(super) fn open_mini(&mut self) {
        let Some(id) = self.mini_target() else { return };
        let Some(notify) = self.managed.notify.clone() else {
            return;
        };
        if let Some(f) = Floating::open(id.to_owned(), move |token, action| {
            notify(Update::Floating(token, action))
        }) {
            self.floating = Some(f);
        } else {
            self.notice = "Could not open the progress window.".into();
        }
    }
    pub(super) fn sync_mini(&mut self, cx: &mut Cx<'_, Update>) {
        let Some(f) = &self.floating else { return };
        let Some(job) = self.jobs.iter().find(|j| j["id"] == f.job) else {
            self.floating = None;
            return;
        };
        let command = self.mini_command(job);
        #[cfg(unix)]
        let supports_management = crate::floating::supports_window_management(cx.window());
        #[cfg(windows)]
        let supports_management = true;
        let away = supports_management && (cx.hidden() || cx.window().is_minimized() == Some(true));
        if let Some(gfx) = cx.gfx() {
            let f = self.floating.as_mut().unwrap();
            f.sync(
                job,
                self.online,
                command,
                self.dark,
                self.contrast.as_ref(),
                gfx,
            );
            f.visibility(away);
        }
    }
    pub(super) fn mini_action(
        &mut self,
        cx: &mut Cx<'_, Update>,
        token: uuid::Uuid,
        action: Action,
    ) {
        let Some(f) = self.floating.as_mut().filter(|f| f.token == token) else {
            return;
        };
        #[cfg(unix)]
        let supports_management = crate::floating::supports_window_management(cx.window());
        #[cfg(windows)]
        let supports_management = true;
        let id = f.job.clone();
        #[cfg(windows)]
        let displayed = f.displayed();
        #[cfg(unix)]
        let displayed = match action {
            Action::Primary => return,
            Action::PrimaryAt(revision) => f.primary_at(revision),
            _ => None,
        };
        match action {
            Action::Close => self.floating = None,
            Action::Pin if supports_management => f.pinned = !f.pinned,
            Action::Pin => return,
            Action::Redraw => f.invalidate(),
            _ => {
                let Some(job) = self.jobs.iter().find(|j| j["id"] == id) else {
                    return;
                };
                if action != Action::Locate {
                    let current = self.mini_command(job);
                    if Some(current) != displayed {
                        return;
                    }
                    let kind = match current {
                        Command::Pause => Some("job.pause"),
                        Command::Resume => Some("job.resume"),
                        Command::Folder => Some("job.reveal"),
                        Command::Details => None,
                    };
                    if let Some(kind) = kind {
                        self.send(kind, json!({"jobId":id}), false);
                        return;
                    }
                }
                if supports_management {
                    if cx.hidden() {
                        cx.show_window();
                    }
                    if cx.window().is_minimized() == Some(true) {
                        cx.restore();
                    }
                    cx.window().focus_window();
                }
                if self.shell_input() {
                    self.reveal_job(&id);
                }
            }
        }
    }
}

#[test]
fn popout_actions_follow_the_original_job_and_stop_on_disconnect() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["jobs"]}),
        snapshot: json!({"settings":{},"jobs":[
            {"id":"first","state":"downloading","fileName":"one.zip","canPause":true},
            {"id":"second","state":"paused","fileName":"two.zip","canResume":true}
        ]}),
    });
    ui.command("row:first");
    let target = ui.mini_target().unwrap().to_owned();
    ui.command("row:second");
    assert_eq!(ui.mini_target(), Some("second"));
    let action = |ui: &Desktop| {
        ui.jobs
            .iter()
            .find(|j| j["id"] == target)
            .map(|j| ui.mini_command(j))
    };
    assert_eq!(action(&ui), Some(Command::Pause));
    ui.apply(Update::Events(vec![json!({"type":"job.event","payload":{"job":{"id":"first","state":"paused","canResume":true}}})]));
    assert_eq!(action(&ui), Some(Command::Resume));
    ui.apply(Update::Offline);
    assert_eq!(action(&ui), Some(Command::Details));
    assert_eq!(ui.mini_target(), None);
}

#[test]
fn popout_requires_one_visible_job_without_mixed_provider_selection() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["jobs"]}),
        snapshot: json!({"settings":{},"jobs":[
            {"id":"one","state":"paused","fileName":"one.zip","canResume":true}
        ]}),
    });
    ui.command("row:one");
    assert_eq!(ui.mini_target(), Some("one"));
    assert!(ui.strip_enabled("inspector.float"));
    ui.list.provider_selected.insert("remote".into());
    assert_eq!(ui.mini_target(), None);
    assert!(!ui.strip_enabled("inspector.float"));
    ui.list.provider_selected.clear();
    ui.search("unmatched");
    assert_eq!(ui.mini_target(), None);
    assert!(!ui.strip_enabled("inspector.float"));
}
