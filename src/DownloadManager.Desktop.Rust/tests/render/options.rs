use super::Canvas;
use super::*;
use inbound_desktop::options::Options;

// Indexed by navigation command, including the server's default page at index 2.
const LOCAL: [&str; 13] = [
    "options-local",
    "options-local--save-to",
    "options-local--downloads",
    "options-local--connection",
    "options-local--proxy",
    "options-local--site-logins",
    "options-local--updates",
    "options-local--sounds",
    "options-local--torbox-account",
    "options-local--torrents",
    "options-local--extraction",
    "options-local--web-ui",
    "options-local--remote-files",
];
const SERVER: [&str; 7] = [
    "options-server--this-pc",
    "options-server--sounds-on-this-pc",
    "options-server",
    "options-server--torbox-account-home-nas-lan",
    "options-server--extraction-home-nas-lan",
    "options-server--web-ui-on-this-pc",
    "options-server--remote-files-on-this-pc",
];

fn host(jobs: &[Value], server: bool) -> (Value, Value) {
    let Update::Ready {
        mut hello,
        mut snapshot,
    } = ready(jobs)
    else {
        unreachable!()
    };
    hello["capabilities"] = json!([
        "jobs",
        "settings",
        "settingsCompareAndSwap",
        "status",
        "remote",
        "programSettings",
        "archives",
        "archiveSavedPasswords",
        "sites",
        "torrents"
    ]);
    let settings = &mut snapshot["settings"];
    settings["revision"] = json!(17);
    settings["useCategoryFolders"] = json!(true);
    settings["useTorrentCategoryFolders"] = json!(true);
    settings["autoResumeUnfinishedOnStartup"] = json!(true);
    settings["defaultConnections"] = json!(8);
    settings["maxConnectionsPerHost"] = json!(16);
    settings["globalSpeedLimitBytesPerSecond"] = Value::Null;
    if server {
        hello["hostKind"] = json!("server");
        hello["serverName"] = json!("home-nas.lan");
        hello["serverUrl"] = json!("https://home-nas.lan");
        hello["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("folders"));
        settings["maxConcurrentDownloads"] = json!(4);
        settings["defaultDownloadDirectory"] = json!("/srv/downloads");
    } else {
        hello["capabilities"].as_array_mut().unwrap().extend([
            json!("updater"),
            json!("completionActions"),
            json!("folderPicker"),
            json!("savingPauses"),
            json!("tray"),
        ]);
        snapshot["status"]["extensionsSeen"] = json!({"chrome":"2026-11-12T10:25:00Z"});
        let settings = &mut snapshot["settings"];
        let local = json!({
            "defaultDownloadDirectory":r"C:\Users\me\Downloads",
            "launchAtStartup":true,"theme":"Dark",
            "preventSleepWhileDownloading":true,
            "closeWindowCompletely":false,"browserIntegrationEnabled":true,"clipboardMonitoring":false,
            "notifyOnCompletion":true,"showCompletionDialog":true,"playCompletionSound":true,
            "autoCheckUpdates":true,"updateCheckIntervalHours":24,
            "maxConcurrentDownloads":3,
            "connectionProfiles":[{"pattern":"dumps.wikimedia.org","maxConnections":4}],
            "customCategories":[{"id":"datasets","name":"Datasets","extensions":["csv","parquet","tar.gz","jsonl"],
                "destinationDirectory":r"C:\Users\me\Downloads\Datasets"}],
            "categoryFolders":{"video":r"C:\Users\me\Downloads\Video","compressed":r"C:\Users\me\Downloads\Compressed"},
            "favoriteFolders":[{"name":"Videos","path":r"C:\Users\me\Downloads\Video"}],
            "proxy":{"mode":"none","hasPassword":false},
            "siteLogins":[{"id":"50000000-0000-4000-8000-000000000001","site":"https://data.example.org/private/",
                "username":"analyst","hasPassword":true}],
            "eventSoundFiles":{"completed":"@system","failed":r"C:\Users\me\Music\alert.wav","queueFinished":""},
            "torrentsEnabled":true,"torrentRoute":"thisPc","torrentChooseFiles":true,"torrentHandler":true,
            "torrentListenPort":0,"torrentUpnp":true,"torrentSeedAfterDownload":true,"torrentUploadLimit":0,
            "torrentDht":true,"torrentPex":true,"torrentLsd":true,"torrentEncryption":"prefer","torrentUseProxy":false
        });
        settings
            .as_object_mut()
            .unwrap()
            .extend(local.as_object().unwrap().clone());
    }
    (hello, snapshot)
}

fn pc_host(jobs: &[Value], managed: bool) -> (Value, Value) {
    let (hello, mut snapshot) = host(jobs, false);
    if managed {
        snapshot["settings"]["theme"] = json!("System");
        snapshot["settings"]["eventSoundFiles"]["failed"] = json!("@system");
    }
    (hello, snapshot)
}

fn options_workspace(managed: bool) -> Desktop {
    let jobs = main_jobs();
    let mut ui = Desktop::default();
    ui.dark = true;
    let (hello, snapshot) = pc_host(&jobs, managed);
    ui.apply(Update::Ready { hello, snapshot });
    if managed {
        let (hello, snapshot) = host(&jobs, true);
        ui.apply(Update::Ready { hello, snapshot });
    }
    ui.select(jobs[1]["id"].as_str().unwrap());
    workspace(&mut ui, &jobs);
    history(&mut ui, &jobs[1]);
    http_details(&mut ui, &jobs[1]);
    ui
}

fn local_status(request: &str) -> (&'static str, Value) {
    match request {
        "webui.get" => (
            "webui.status",
            json!({
                "enabled":true,"hasPassword":true,"state":"running","port":8080,
                "localOnly":true,"firewall":"missing","alsoReachableAs":["nas"],
                "addresses":["http://192.168.1.20:8080","http://nas:8080"]
            }),
        ),
        "sites.get" => (
            "sites.status",
            json!({
                "enabled":true,"rclone":"running","rcloneVersion":"1.69.1","rcloneInstalled":"1.69.1",
                "rcloneSource":"downloaded","autoUpdateRclone":true,"maxTransfers":4,
                "rcloneUpdate":{"version":"1.69.3","state":"ready"}
            }),
        ),
        _ => panic!("unexpected local request: {request}"),
    }
}

// Replay only reads requested by page navigation. Never supply a key or password.
fn reply(ui: &mut Desktop, managed: bool, page: usize) {
    match (managed, page) {
        (false, 8) | (true, 3) => {
            let mut account = json!({"provider":"torbox","providerName":"TorBox","hasKey":!managed});
            if !managed {
                account["plan"] = json!("Pro");
                account["premium"] = json!(true);
                account["premiumUntil"] = json!("2027-03-03T00:00:00Z");
                account["checkedAt"] = json!("2026-12-15T15:00:00Z");
            }
            ui.broadcast("remote.account.result", json!({"ok":true,"accounts":[account]}));
        }
        (false, 10) | (true, 4) => ui.broadcast("archive.settings.result", json!({
            "ok":true,"settings":{"autoExtract":true,"destination":"subfolder","preserveFolders":true,
                "conflictPolicy":"rename","deleteArchives":false,"savedPasswords":0},
            "tool":{"found":true,"message":"7-Zip 24.08 is ready."}
        })),
        (false, 11 | 12) => {
            let (kind, body) = local_status(if page == 11 { "webui.get" } else { "sites.get" });
            ui.broadcast(kind, body);
        }
        _ => return,
    }
    ui.command("dismiss");
}

// Exclude the title, selection rail, footer and shell. Changing just the selected
// label or the Apply button must not count as changing the form.
fn form(canvas: &Canvas) -> Vec<u8> {
    let stride = canvas.bitmap.width as usize * 4;
    canvas
        .bitmap
        .pixels
        .chunks_exact(stride)
        .take(canvas.px(830))
        .skip(canvas.px(190))
        .flat_map(|row| row[canvas.px(550) * 4..canvas.px(1230) * 4].iter().copied())
        .collect()
}

fn pages(managed: bool, scenes: &[&str], initial: usize) {
    let mut ui = options_workspace(managed);
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let shell = form(&canvas);
    ui.command("options");
    canvas.draw(&mut ui);
    let opened = form(&canvas);
    assert!(opened != shell, "{} did not open", scenes[initial]);
    let mut forms = Vec::new();
    for (page, scene) in scenes.iter().enumerate() {
        ui.command(&format!("options.page:{page}"));
        reply(&mut ui, managed, page);
        canvas.draw(&mut ui);
        // A server snapshot alone exercises the disconnected local-page guard.
        // Capture those pages below with the separate PC connection attached.
        if !managed || (2..=4).contains(&page) {
            canvas.save(scene);
        }
        let body = form(&canvas);
        assert!(
            body != shell && !forms.contains(&body),
            "{scene} failed to navigate"
        );
        forms.push(body);
    }
    assert!(forms[initial] == opened, "wrong initial Options page");
    ui.command(&format!("options.page:{initial}"));
    canvas.draw(&mut ui);
    assert!(form(&canvas) == opened, "returning lost the initial form");
    ui.command("options.cancel");
    canvas.draw(&mut ui);
    assert!(
        form(&canvas) == shell,
        "Cancel did not restore the workspace"
    );
}

#[test]
fn local_pages() {
    pages(false, &LOCAL, 0);
}

#[test]
fn managed_pages() {
    pages(true, &SERVER, 2);
    let mut ui = options_workspace(true);
    let mut canvas = Canvas::new(1.);
    let jobs = main_jobs();
    let (server, remote) = host(&jobs, true);
    let (pc, local) = pc_host(&jobs, true);
    let mut dialog = Options::default();
    dialog.open(&server, &remote["settings"], true);
    dialog.attach_local(&pc, &local["settings"]);
    for (page, control) in [
        (0, "options.toggle:launchAtStartup"),
        (1, "options.toggle:playCompletionSound"),
        (5, "options.webToggle"),
        (6, "options.sitesInstall"),
    ] {
        let scene = SERVER[page];
        let request = dialog.action(&format!("options.page:{page}"));
        assert_eq!(request.is_some(), page >= 5, "{scene}");
        if let Some((kind, _)) = request {
            assert!(dialog.command_is_local(), "{scene} requested server status");
            let (reply, body) = local_status(&kind);
            dialog.reply(reply, &body);
        }
        canvas.draw(&mut ui);
        let mut painter = Painter::new(&mut canvas.bitmap, &mut canvas.gfx, canvas.scale);
        let bounds = Rect::new(0., 46., 1600., 926.);
        painter.fill_a(bounds, [0; 3], 0.54);
        let mut active = None;
        let mut all_local = None;
        dialog.draw(&mut painter, bounds, true, &mut |rect, id| {
            if id == control {
                active = Some(rect);
            }
            if id == "options.allLocal" {
                all_local = Some(rect);
            }
        });
        let active = active.unwrap_or_else(|| panic!("{scene} missing enabled {control}"));
        if page == 0 {
            // Reference hit targets in logical pixels, independent of raster scale.
            let button = all_local.expect("missing switch to This PC");
            assert!(
                button.contains(565., 277.) && button.contains(725., 264.),
                "Switch: {button:?}, Startup: {active:?}"
            );
            assert!(
                active.contains(570., 370.),
                "Startup checkbox shifted: {active:?}"
            );
        }
        canvas.save(scene);
    }
}

#[test]
fn host_replies_populate_the_local_forms() {
    let mut ui = options_workspace(false);
    let mut canvas = Canvas::new(1.);
    ui.command("options");
    for page in [8, 10, 11, 12] {
        ui.command(&format!("options.page:{page}"));
        canvas.draw(&mut ui);
        let loading = form(&canvas);
        reply(&mut ui, false, page);
        canvas.draw(&mut ui);
        assert!(
            form(&canvas) != loading,
            "{} ignored its reply",
            LOCAL[page]
        );
    }
}

#[test]
fn edits_survive_navigation_but_not_cancel() {
    for (managed, initial, toggle, other) in [
        (false, 0, "launchAtStartup", 2),
        (true, 2, "useCategoryFolders", 0),
    ] {
        let mut ui = options_workspace(managed);
        let mut canvas = Canvas::new(1.);
        canvas.draw(&mut ui);
        let shell = form(&canvas);
        ui.command("options");
        canvas.draw(&mut ui);
        let saved = form(&canvas);
        ui.command(&format!("options.toggle:{toggle}"));
        canvas.draw(&mut ui);
        let draft = form(&canvas);
        assert!(draft != saved, "{toggle} did not change");
        ui.command(&format!("options.page:{other}"));
        canvas.draw(&mut ui);
        assert!(form(&canvas) != draft, "navigation blocked by draft");
        ui.command(&format!("options.page:{initial}"));
        canvas.draw(&mut ui);
        assert!(form(&canvas) == draft, "{toggle} draft lost");
        ui.command("options.cancel");
        canvas.draw(&mut ui);
        let prompt = form(&canvas);
        assert!(prompt != draft && prompt != shell, "missing discard prompt");
        ui.command("confirm.discardOptions");
        canvas.draw(&mut ui);
        assert!(form(&canvas) == shell, "discard did not close Options");
        ui.command("options");
        canvas.draw(&mut ui);
        assert!(form(&canvas) == saved, "{toggle} leaked through Cancel");
    }
}
