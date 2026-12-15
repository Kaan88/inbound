use super::*;

fn queue_workspace() -> (Desktop, Value, Value) {
    let mut jobs = main_jobs();
    // The list counts all members, including finished jobs. Leave the last
    // transfer outside both queues; the two waiting jobs belong to Night.
    for (i, j) in jobs.iter_mut().take(14).enumerate() {
        let night = matches!(i, 10 | 11);
        j["isQueued"] = json!(true);
        j["queueId"] = json!(if night { 2 } else { 1 });
        j["queueName"] = json!(if night { "Night queue" } else { "Main queue" });
        j["priority"] = json!(0);
        j["createdAt"] = json!(format!("2026-12-09T10:{i:02}:00Z"));
    }
    let Update::Ready {
        mut hello,
        mut snapshot,
    } = ready(&jobs)
    else {
        unreachable!()
    };
    hello["capabilities"].as_array_mut().unwrap().extend(
        [
            "jobs",
            "settings",
            "settingsCompareAndSwap",
            "queueIdentity",
            "queueConditionalMove",
            "sites",
        ]
        .map(Value::from),
    );
    let settings = &mut snapshot["settings"];
    settings["defaultQueueId"] = json!(1);
    settings["revision"] = json!(17);
    settings["allowSystemCompletionActions"] = json!(false);
    settings["queues"] = json!([
        {
            "id":1,"generation":"10000000-0000-4000-8000-000000000001","order":0,
            "name":"Main queue","isRunning":true,"maxConcurrentDownloads":3,
            "quotaEnabled":false,"quotaBytes":209715200,"quotaWindowHours":5,
            "quotaBytesUsed":0,"retryLimit":null,"jobOrder":[]
        },
        {
            "id":2,"generation":"10000000-0000-4000-8000-000000000002","order":1,
            "name":"Night queue","isRunning":false,"maxConcurrentDownloads":1,
            "quotaEnabled":true,"quotaBytes":53_687_091_200_u64,"quotaWindowHours":24,
            "quotaWindowStart":"2026-12-15T01:00:00Z","quotaBytesUsed":1048576,
            "resetQuota":false,"retryLimit":3,"jobOrder":[jobs[10]["id"],jobs[11]["id"]]
        }
    ]);
    settings["schedules"] = json!([{
        "id":"20000000-0000-4000-8000-000000000001","queueId":2,"name":"Night downloads",
        "kind":"daily","startDate":null,"days":"Mon,Tue,Wed,Thu,Fri,Sat,Sun",
        "enabled":true,"startTime":"01:00","stopTime":"07:00","siteTransfers":true,
        "startOnHostStartup":false,"timedStartEnabled":true,"repeatEveryMinutes":null,
        "openFileWhenDone":false,"exitWhenDone":false,"shutdownWhenDone":false,
        "shutdownMode":"shutdown","forceShutdown":false
    }]);
    let settings = settings.clone();
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(Update::Ready { hello, snapshot });
    ui.select(jobs[1]["id"].as_str().unwrap());
    workspace(&mut ui, &jobs);
    history(&mut ui, &jobs[1]);
    http_details(&mut ui, &jobs[1]);
    (ui, settings, jobs[10].clone())
}

// Inside the scheduler's right pane, excluding the tabs, sidebar and footer.
// A selection highlight alone must not count as changing queue data.
fn pane(canvas: &Canvas) -> Vec<u8> {
    region(canvas, 575, 220, 1265, 800)
}

fn region(canvas: &Canvas, x: usize, y: usize, right: usize, bottom: usize) -> Vec<u8> {
    canvas
        .bitmap
        .pixels
        .chunks_exact(canvas.bitmap.width as usize * 4)
        .take(canvas.px(bottom))
        .skip(canvas.px(y))
        .flat_map(|row| row[canvas.px(x) * 4..canvas.px(right) * 4].iter().copied())
        .collect()
}

#[test]
fn scheduler_renders_each_queue_and_preserves_edits_until_discard() {
    let (mut ui, _, _) = queue_workspace();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let shell = canvas.dialog_content();
    ui.command("scheduler");
    let mut bodies = Vec::new();
    for (select, base) in [
        ("queue.select:0", "scheduler--main-queue"),
        ("queue.select:1", "scheduler"),
    ] {
        ui.command(select);
        for (tab, suffix) in [
            ("schedule", ""),
            ("files", "--files"),
            ("limits", "--limits"),
        ] {
            ui.command(&format!("queue.tab:{tab}"));
            let scene = format!("{base}{suffix}");
            canvas.capture_dialog(&mut ui, &scene);
            let body = pane(&canvas);
            assert!(!bodies.contains(&body), "{scene} repeated another pane");
            bodies.push(body);
        }
    }
    ui.command("queue.tab:schedule");
    ui.command("queue.day:Sun");
    ui.command("queue.check:siteTransfers");
    canvas.draw(&mut ui);
    let edited = pane(&canvas);
    assert!(edited != bodies[3]);
    ui.command("queue.select:0");
    ui.command("queue.select:1");
    canvas.draw(&mut ui);
    assert!(pane(&canvas) == edited);
    ui.command("queue.cancel");
    canvas.draw(&mut ui);
    assert!(pane(&canvas) != edited && canvas.dialog_content() != shell);
    ui.command("queue.cancel");
    canvas.draw(&mut ui);
    assert!(pane(&canvas) == edited);
    ui.command("queue.cancel");
    ui.command("queue.discard");
    canvas.draw(&mut ui);
    assert!(canvas.dialog_content() == shell);
}

#[test]
fn scheduler_retries_a_rejected_apply_and_loads_the_host_result() {
    let (mut ui, mut settings, _) = queue_workspace();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let shell = canvas.dialog_content();
    ui.command("scheduler");
    ui.command("queue.select:1");
    ui.command("queue.tab:limits");
    canvas.draw(&mut ui);
    let original = pane(&canvas);
    ui.command("queue.quota");
    canvas.draw(&mut ui);
    let draft = pane(&canvas);
    assert!(original != draft);
    ui.command("queue.save");
    ui.broadcast(
        "settings.result",
        json!({"ok":false,"settings":settings,"error":"Settings changed."}),
    );
    canvas.draw(&mut ui);
    assert!(pane(&canvas) == draft);
    ui.command("queue.save");
    settings["revision"] = json!(18);
    settings["queues"][1]["quotaEnabled"] = json!(false);
    settings["queues"][1]["maxConcurrentDownloads"] = json!(4);
    ui.broadcast("settings.result", json!({"ok":true,"settings":settings}));
    canvas.draw(&mut ui);
    let saved = pane(&canvas);
    assert!(saved != draft && saved != original);
    ui.command("queue.cancel");
    canvas.draw(&mut ui);
    assert!(canvas.dialog_content() == shell);
}

#[test]
fn queue_dialogs_cancel_back_to_list_and_protect_the_default() {
    let (mut ui, _, _) = queue_workspace();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    ui.command("queues");
    canvas.capture_dialog(&mut ui, "queues");
    let list = canvas.dialog_content();
    ui.command("queue.delete:0");
    canvas.draw(&mut ui);
    assert!(canvas.dialog_content() == list);
    for (action, scene) in [
        ("queue.edit:1", "queue-editor"),
        ("queue.files:1", "queue-files"),
        ("queue.delete:1", "confirm-queue"),
    ] {
        ui.command(action);
        canvas.capture_dialog(&mut ui, scene);
        let opened = canvas.dialog_content();
        if scene == "queue-editor" {
            ui.command("queue.quota");
        } else if scene == "queue-files" {
            ui.command("queue.down");
        }
        if scene != "confirm-queue" {
            canvas.draw(&mut ui);
            assert!(canvas.dialog_content() != opened, "{scene} ignored edit");
            let edited = canvas.dialog_content();
            ui.command("queue.cancel");
            canvas.draw(&mut ui);
            assert!(canvas.dialog_content() != list && canvas.dialog_content() != edited);
            ui.command("queue.cancel");
            canvas.draw(&mut ui);
            assert!(canvas.dialog_content() == edited, "{scene} lost edits");
            ui.command("queue.cancel");
            ui.command("queue.discard");
        } else {
            ui.command("queue.cancel");
        }
        canvas.draw(&mut ui);
        assert!(canvas.dialog_content() == list, "{scene} failed to cancel");
    }
}

#[test]
fn queue_move_requires_a_matching_job_reply_and_updates_both_counts() {
    let (mut ui, _, mut job) = queue_workspace();
    let mut canvas = Canvas::new(1.);
    ui.command("queues");
    canvas.draw(&mut ui);
    let list = canvas.dialog_content();
    // Only the leading digits of each summary, excluding the state and buttons.
    let main_digits = |canvas: &Canvas| region(canvas, 519, 445, 533, 463);
    let night_digits = |canvas: &Canvas| region(canvas, 519, 545, 526, 563);
    let main_count = main_digits(&canvas);
    let night_count = night_digits(&canvas);
    ui.command("queue.files:1");
    ui.command("queue.move");
    ui.command("queue.save");
    // A confirmed rejection returns the file for explicit retargeting.
    // An ambiguous success must not be retried (queues::files::tests).
    ui.broadcast(
        "job.actionResult",
        json!({"ok":false,"error":"Queue busy","job":job}),
    );
    canvas.draw(&mut ui);
    let rejected = canvas.dialog_content();
    assert!(rejected != list);
    ui.command("queue.destination");
    ui.command("queue.move");
    ui.command("queue.save");
    job["queueId"] = json!(1);
    job["queueName"] = json!("Main queue");
    ui.broadcast("job.actionResult", json!({"ok":true,"job":job}));
    canvas.draw(&mut ui);
    let moved = canvas.dialog_content();
    assert!(moved != rejected && moved != list);
    assert!(main_digits(&canvas) != main_count);
    assert!(night_digits(&canvas) != night_count);
    ui.command("queue.files:1");
    canvas.draw(&mut ui);
    let one_file = canvas.dialog_content();
    assert!(one_file != moved);
    ui.command("queue.down");
    canvas.draw(&mut ui);
    assert!(canvas.dialog_content() == one_file);
}
