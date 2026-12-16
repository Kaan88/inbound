use super::*;

impl Desktop {
    pub(super) fn quick_available(&self) -> bool {
        self.online
            && self.supports("jobs")
            && !self.pending_write()
            && !self.lifecycle.exit_pending
    }

    pub(super) fn quick_queue_jobs(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        if !self.supports("settings") {
            return ids;
        }
        for job in self.visible() {
            if queue_menu::waiting_queue(&self.settings, job).is_some()
                && let Some(id) = job["id"].as_str().filter(|id| !id.is_empty())
            {
                ids.insert(id.to_owned());
            }
        }
        ids
    }

    pub(super) fn quick_row(&mut self, action: &str, id: &str) {
        if !self.shell_input() || !self.quick_available() {
            return;
        }
        let Some(job) = self.visible().iter().find(|j| j["id"] == id) else {
            return;
        };
        let password = action == "password"
            && job["state"] == "completed"
            && job["fileRemovedAfterExtraction"] != true
            && self.list.extraction.get(id).is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "Password needed" | "Password required" | "Wrong password"
                )
            });
        if action != "float" && !password && list::quick_action(job) != Some(action) {
            return;
        }
        let command = match action {
            "float" if cfg!(windows) => "inspector.float",
            "queue"
                if self.supports("settings")
                    && queue_menu::waiting_note(&self.settings, job).is_some() =>
            {
                "inspector.queue"
            }
            "pause" if job["canPause"] == true => "stop",
            "resume" if job["canResume"] == true => "resume",
            "folder" if self.shell_file_allowed(job, false) => "inspector.folder",
            "password" if !self.supports("archives") => return,
            "password" | "refreshUrl" => {
                self.command(&format!("{action}:{id}"));
                return;
            }
            _ => return,
        };
        self.select_shell_row(&format!("row:{id}"), Mods::default());
        if self.list.selected.len() == 1
            && self.list.selected.contains(id)
            && self.detail_id() == Some(id)
        {
            self.command(command);
        }
    }
}
#[test]
fn stale_and_unavailable_quick_actions_do_not_replace_selection() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready{
        hello:json!({"hostKind":"windows","capabilities":["jobs","settings"]}),
        snapshot:json!({"jobs":[{"id":"a","state":"completed"},{"id":"b","state":"queued","queueId":4,"isQueued":true}],"settings":{"queues":[{"id":4,"name":"Evening","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0","isRunning":false}]}})
    });
    ui.select_shell_row("row:a", Mods::default());
    for verb in [
        "delete",
        "resume",
        "pause",
        "folder",
        "password",
        "refreshUrl",
    ] {
        ui.command(&format!("quick:{verb}:b"));
        assert_eq!(ui.list.focus.as_deref(), Some("a"));
    }
    ui.command("quick:queue:b");
    assert_eq!(ui.list.focus.as_deref(), Some("b"));
    assert!(ui.screens.queues.visible());
}

#[cfg(windows)]
#[test]
fn quick_actions_enforce_refresh_eligibility_archives_capability_and_valid_waiting_note() {
    let valid_gen = "e503282d-962b-4d24-901a-0ee1fdf6e4f0";
    let snapshot = json!({
        "jobs": [
            {
                "id": "ok-refresh",
                "fileName": "ok.zip",
                "state": "failed",
                "url": "https://example.test/ok.zip",
                "canResume": true,
                "failure": {"kind": "expiredUrl", "httpStatus": 410}
            },
            {
                "id": "remote-src",
                "fileName": "r1.zip",
                "state": "failed",
                "url": "https://example.test/r1.zip",
                "remoteSource": {"provider": "torbox"},
                "canResume": true,
                "failure": {"kind": "expiredUrl", "httpStatus": 410}
            },
            {
                "id": "remote-scheme",
                "fileName": "r2.zip",
                "state": "failed",
                "url": "REMOTE://torbox/file/1",
                "canResume": true,
                "failure": {"kind": "expiredUrl", "httpStatus": 410}
            },
            {
                "id": "local-net",
                "fileName": "lan.zip",
                "state": "failed",
                "url": "http://192.168.1.2/lan.zip",
                "canResume": true,
                "failure": {"kind": "forbidden", "message": "Local network destinations are blocked."}
            },
            {
                "id": "pw",
                "fileName": "secret.7z",
                "state": "completed",
                "needsPassword": true,
                "archive": {"id": "set1", "needsPassword": true}
            },
            {
                "id": "q-valid",
                "fileName": "valid.bin",
                "state": "queued",
                "isQueued": true,
                "queueId": 4,
                "canPause": true
            },
            {
                "id": "q-missing",
                "fileName": "missing.bin",
                "state": "queued",
                "isQueued": true,
                "queueId": 99,
                "canPause": true
            },
            {
                "id": "q-nil-gen",
                "fileName": "nilgen.bin",
                "state": "queued",
                "isQueued": true,
                "queueId": 5,
                "canPause": true
            }
        ],
        "settings": {
            "queues": [
                {"id": 4, "name": "Evening", "generation": valid_gen, "isRunning": false},
                {"id": 5, "name": "Broken", "generation": "00000000-0000-0000-0000-000000000000", "isRunning": false}
            ]
        }
    });

    let mut bitmap = mdshared_text::Bitmap::new(1600, 1000);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let bounds = Rect::new(0., 0., 1600., 1000.);

    // Without "archives" capability: password quick action must not be emitted or run.
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"hostKind": "windows", "capabilities": ["jobs", "settings"]}),
        snapshot: snapshot.clone(),
    });
    ui.list.select_all(&ui.jobs);
    ui.draw(&mut Painter::new(&mut bitmap, &mut gfx, 1.), bounds);
    let has = |d: &Desktop, target: &str| d.hits.iter().any(|(_, id)| id == target);

    // Refresh URL eligibility unified across inline status button and quick tray.
    assert!(has(&ui, "refreshUrl:ok-refresh"));
    assert!(has(&ui, "quick:refreshUrl:ok-refresh"));
    for blocked in ["remote-src", "remote-scheme", "local-net"] {
        assert!(!has(&ui, &format!("refreshUrl:{blocked}")), "{blocked}");
        assert!(
            !has(&ui, &format!("quick:refreshUrl:{blocked}")),
            "{blocked}"
        );
        assert!(has(&ui, &format!("quick:resume:{blocked}")), "{blocked}");
    }

    // Password requires "archives" capability.
    assert!(!has(&ui, "quick:password:pw"));
    assert!(!has(&ui, "password:pw"));

    // Queue quick actions (both clickable status and tray button) require valid waiting_note.
    assert!(has(&ui, "quick:queue:q-valid"));
    assert!(!has(&ui, "quick:queue:q-missing"));
    assert!(!has(&ui, "quick:queue:q-nil-gen"));

    // Dispatching blocked quick actions must not open screens or change selection.
    ui.select_shell_row("row:ok-refresh", Mods::default());
    for cmd in [
        "quick:refreshUrl:remote-src",
        "quick:refreshUrl:remote-scheme",
        "quick:refreshUrl:local-net",
        "quick:password:pw",
        "quick:queue:q-missing",
        "quick:queue:q-nil-gen",
    ] {
        ui.command(cmd);
        assert_eq!(ui.list.focus.as_deref(), Some("ok-refresh"), "{cmd}");
        assert!(!ui.screens.covers_inspector(), "{cmd}");
        assert!(!ui.screens.queues.visible(), "{cmd}");
        assert!(!ui.archive.visible(), "{cmd}");
    }

    // Eligible refreshUrl quick action opens the refresh screen.
    ui.command("quick:refreshUrl:ok-refresh");
    assert!(ui.screens.covers_inspector());

    // With "archives" capability enabled, quick:password:pw is emitted and opens password prompt;
    // joined extraction label on a non-completed job is still rejected.
    let mut ui_arch = Desktop::default();
    ui_arch.apply(Update::Ready {
        hello: json!({"hostKind": "windows", "capabilities": ["jobs", "settings", "archives"]}),
        snapshot: snapshot.clone(),
    });
    ui_arch
        .list
        .extraction
        .insert("q-valid".into(), "Password needed".into());
    ui_arch.list.select_all(&ui_arch.jobs);
    ui_arch.draw(&mut Painter::new(&mut bitmap, &mut gfx, 1.), bounds);
    assert!(has(&ui_arch, "quick:password:pw"));
    assert!(!has(&ui_arch, "quick:password:q-valid"));
    ui_arch.select_shell_row("row:ok-refresh", Mods::default());
    ui_arch.command("quick:password:q-valid");
    assert_eq!(ui_arch.list.focus.as_deref(), Some("ok-refresh"));
    assert!(!ui_arch.archive.visible());

    // Without "settings" capability, even a job with a valid queue gets no quick:queue hit.
    let mut ui_no_settings = Desktop::default();
    ui_no_settings.apply(Update::Ready {
        hello: json!({"hostKind": "windows", "capabilities": ["jobs", "archives"]}),
        snapshot,
    });
    ui_no_settings.list.select_all(&ui_no_settings.jobs);
    ui_no_settings.draw(&mut Painter::new(&mut bitmap, &mut gfx, 1.), bounds);
    assert!(!has(&ui_no_settings, "quick:queue:q-valid"));
}
