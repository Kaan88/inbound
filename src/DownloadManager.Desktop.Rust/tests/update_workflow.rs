//! Offscreen G27 interactions. No Host, browser, or installer is started.
use inbound_desktop::updates::Updates;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::json;
use std::collections::HashMap;

fn frame(dialog: &mut Updates) -> HashMap<String, Rect> {
    let mut bitmap = Bitmap::new(640, 400);
    let mut gfx = Gfx::new();
    let mut hits = HashMap::new();
    dialog.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 640., 400.),
        false,
        &mut |area, id| {
            hits.insert(id.to_owned(), area);
        },
    );
    hits
}

#[test]
fn long_notes_scroll_without_moving_actions_and_reset_on_download() {
    let mut dialog = Updates::default();
    let hello = json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]});
    assert_eq!(dialog.open(&hello).unwrap().0, "update.check");
    let notes: Vec<_> = (1..=24)
        .map(|i| json!({"tags":["windows"],"text":format!("Change {i} in the download list.")}))
        .collect();
    dialog.reply(
        "update.checkResult",
        &json!({"ok":true,"status":"updateAvailable","availableVersion":"0.9.4",
                "size":1024,"sha256":"ab".repeat(32),"notes":notes}),
    );

    let top = frame(&mut dialog);
    assert!(top.contains_key("update.down"));
    assert!(!top.contains_key("update.up"));
    assert!(!top.contains_key("update.notes"));
    let mut hits = top.clone();
    for _ in 0..32 {
        if !hits.contains_key("update.down") {
            break;
        }
        assert!(dialog.action("update.down").is_none());
        hits = frame(&mut dialog);
        for id in ["update.later", "update.download"] {
            let (a, b) = (top[id], hits[id]);
            assert_eq!((a.x, a.y, a.w, a.h), (b.x, b.y, b.w, b.h));
        }
    }
    assert!(!hits.contains_key("update.down"));
    assert!(hits.contains_key("update.up"));
    assert!(hits["update.notes"].bottom() <= hits["update.later"].y);
    assert!(dialog.action("update.up").is_none());
    assert!(!frame(&mut dialog).contains_key("update.notes"));

    // Download from mid-scroll: the new progress header must be in view.
    assert_eq!(
        dialog.action("update.download").unwrap().0,
        "update.download"
    );
    let progress = frame(&mut dialog);
    assert!(progress.contains_key("update.cancel"));
    assert!(progress.contains_key("update.down"));
    assert!(!progress.contains_key("update.up"));
    assert!(!progress.contains_key("update.notes"));
    assert!(!progress.contains_key("update.download"));

    dialog.reply(
        "update.downloadResult",
        &json!({"ok":true,"size":1024,"sha256":"ab".repeat(32)}),
    );
    assert!(frame(&mut dialog).contains_key("update.install"));
    for _ in 0..8 {
        dialog.action("update.down");
    }
    assert!(frame(&mut dialog).contains_key("update.up"));
    let active = json!({"job":{"id":"live","state":"downloading"}});
    dialog.reply("job.event", &active);
    let warning = frame(&mut dialog);
    assert!(warning.contains_key("update.installAnyway"));
    assert!(
        !warning.contains_key("update.up"),
        "new warning must be in view"
    );
    dialog.action("update.down");
    dialog.reply("job.event", &active);
    assert!(frame(&mut dialog).contains_key("update.up"));
}
fn frame_sized(dialog: &mut Updates, w: u32, h: u32, dark: bool) -> (Bitmap, Vec<(String, Rect)>) {
    let mut bitmap = Bitmap::new(w, h);
    let mut gfx = Gfx::new();
    let mut hits = Vec::new();
    dialog.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., w as f32, h as f32),
        dark,
        &mut |area, id| {
            assert!(
                area.w > 0. && area.h > 0. && area.right() <= w as f32 && area.bottom() <= h as f32,
                "hit target {id} out of bounds: {area:?}"
            );
            hits.push((id.to_owned(), area));
        },
    );
    assert!(bitmap.pixels.iter().any(|&v| v != 0));
    (bitmap, hits)
}

fn hit_ids(hits: &[(String, Rect)]) -> Vec<&str> {
    hits.iter().map(|(id, _)| id.as_str()).collect()
}

fn win_hello() -> serde_json::Value {
    json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]})
}

#[test]
fn up_to_date_not_installed_and_check_failure_workflows() {
    let mut dialog = Updates::default();

    // Non-Windows / missing updater capability stays local-only with no IPC request.
    for unsupported in [
        json!({"hostKind":"server","hostVersion":"0.9.3","capabilities":["updater"]}),
        json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":[]}),
    ] {
        assert!(dialog.open(&unsupported).is_none());
        let (_, hits) = frame_sized(&mut dialog, 760, 520, true);
        assert_eq!(hit_ids(&hits), vec!["update.close", "update.close"]);
        assert!(dialog.action("update.download").is_none());
        assert!(dialog.action("update.check").is_none());
        assert!(dialog.action("update.close").is_none());
        assert!(!dialog.visible());
    }

    // Checking -> retryable CheckFailed -> Try again -> UpToDate -> Close.
    assert_eq!(
        dialog.open(&win_hello()),
        Some(("update.check".into(), json!({})))
    );
    let (_, checking) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(hit_ids(&checking), vec!["update.close", "update.cancel"]);

    dialog.reply(
        "update.checkResult",
        &json!({"ok":false,"status":"invalid","error":"Update manifest returned HTTP 503."}),
    );
    let (_, failed) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&failed),
        vec!["update.close", "update.close", "update.check"]
    );

    assert_eq!(
        dialog.action("update.check"),
        Some(("update.check".into(), json!({})))
    );
    dialog.reply(
        "update.checkResult",
        &json!({"ok":true,"status":"upToDate","installedVersion":"0.9.3"}),
    );
    let (_, current) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(hit_ids(&current), vec!["update.close", "update.close"]);
    assert_eq!(dialog.badge(), "0.9.3 (latest)");
    assert!(dialog.action("update.close").is_none());
    assert!(!dialog.visible());

    // Non-retryable check failure (notConfigured) offers only Close.
    assert_eq!(dialog.open(&win_hello()).unwrap().0, "update.check");
    dialog.reply(
        "update.checkResult",
        &json!({"ok":false,"status":"notConfigured"}),
    );
    let (_, not_cfg) = frame_sized(&mut dialog, 760, 520, false);
    assert_eq!(hit_ids(&not_cfg), vec!["update.close", "update.close"]);
    assert!(dialog.action("update.check").is_none());
    assert!(dialog.action("update.close").is_none());

    // Portable/dev build (notInstalled) offers only Close and never defers.
    assert_eq!(dialog.open(&win_hello()).unwrap().0, "update.check");
    dialog.reply(
        "update.checkResult",
        &json!({"ok":false,"status":"notInstalled"}),
    );
    let (_, portable) = frame_sized(&mut dialog, 760, 520, false);
    assert_eq!(hit_ids(&portable), vec!["update.close", "update.close"]);
    assert!(dialog.action("update.download").is_none());
    assert!(dialog.action("update.close").is_none());
}

#[test]
fn background_download_continuation_tray_reentry_and_download_failure() {
    let mut dialog = Updates::default();
    let hello = win_hello();
    assert_eq!(dialog.open(&hello).unwrap().0, "update.check");
    dialog.reply(
        "update.checkResult",
        &json!({
            "ok":true,"status":"updateAvailable","installedVersion":"0.9.3",
            "availableVersion":"0.9.4","size":2048,"sha256":"ab".repeat(32),
            "notes":[{"tags":["windows"],"text":"Background download fix."}]
        }),
    );
    let (_, avail) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&avail),
        vec![
            "update.close",
            "update.notes",
            "update.later",
            "update.download"
        ]
    );

    // Start download, cancel to background (must NOT send update.defer).
    assert_eq!(
        dialog.action("update.download"),
        Some(("update.download".into(), json!({})))
    );
    assert!(dialog.action("update.cancel").is_none());
    assert!(!dialog.visible());

    // Tray opens passive progress repeatedly: one observer, no requests, no install/download authority.
    dialog.reply(
        "update.progress",
        &json!({"stage":"downloading","version":"0.9.4","receivedBytes":512,"totalBytes":2048}),
    );
    dialog.open_progress(&hello);
    let (p1, hits1) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(hit_ids(&hits1), vec!["update.close", "update.close"]);
    assert!(dialog.action("update.download").is_none());
    assert!(dialog.action("update.install").is_none());

    dialog.reply(
        "update.progress",
        &json!({"stage":"downloading","version":"0.9.4","receivedBytes":1536,"totalBytes":2048}),
    );
    dialog.open_progress(&hello);
    let (p2, hits2) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(hit_ids(&hits2), vec!["update.close", "update.close"]);
    assert!(p1.pixels != p2.pixels);
    assert!(dialog.action("update.close").is_none());
    assert!(!dialog.visible());

    // Re-opening from Help/tray while still downloading resumes the same download with no duplicate IPC.
    assert!(dialog.open(&hello).is_none());
    let (_, resumed) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&resumed),
        vec!["update.close", "update.notes", "update.cancel"]
    );

    // Tray progress activation while manual Downloading is visible must not replace it.
    dialog.open_progress(&hello);
    let (_, still_manual) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&still_manual),
        vec!["update.close", "update.notes", "update.cancel"]
    );

    // Background failure surfaces on re-entry with Try again.
    assert!(dialog.action("update.cancel").is_none());
    dialog.reply(
        "update.downloadResult",
        &json!({"ok":false,"error":"Connection reset."}),
    );
    assert!(!dialog.visible());
    assert!(dialog.open(&hello).is_none());
    let (_, failed) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&failed),
        vec![
            "update.close",
            "update.notes",
            "update.close",
            "update.download"
        ]
    );

    // Retry download -> completes while hidden -> re-entry opens Ready to install.
    assert_eq!(
        dialog.action("update.download").unwrap().0,
        "update.download"
    );
    assert!(dialog.action("update.cancel").is_none());
    dialog.reply(
        "update.downloadResult",
        &json!({"ok":true,"size":2048,"sha256":"AB".repeat(32)}),
    );
    assert!(!dialog.visible());
    assert!(dialog.open(&hello).is_none());
    let (_, ready) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&ready),
        vec![
            "update.close",
            "update.notes",
            "update.later",
            "update.install"
        ]
    );
}

#[test]
fn active_job_warning_later_default_locked_install_restarting_and_install_failure() {
    let mut dialog = Updates::default();
    let hello = win_hello();
    dialog.reply(
        "jobs.snapshot",
        &json!({
            "status":{"hostVersion":"0.9.3","activeDownloads":0},
            "settings":{"autoResumeUnfinishedOnStartup":true},
            "jobs":[]
        }),
    );
    assert_eq!(dialog.open(&hello).unwrap().0, "update.check");
    dialog.reply(
        "update.checkResult",
        &json!({
            "ok":true,"status":"updateAvailable","availableVersion":"0.9.4",
            "size":2048,"sha256":"ab".repeat(32),
            "notes":[{"tags":["desktop"],"text":"Installer improvements."}]
        }),
    );
    assert_eq!(
        dialog.action("update.download").unwrap().0,
        "update.download"
    );
    dialog.reply(
        "update.downloadResult",
        &json!({"ok":true,"size":2048,"sha256":"ab".repeat(32)}),
    );

    // Ready without active downloads: Install now is primary, Later is secondary.
    let (plain_bmp, plain_hits) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&plain_hits),
        vec![
            "update.close",
            "update.notes",
            "update.later",
            "update.install"
        ]
    );
    let sample = |bmp: &Bitmap, r: Rect| {
        let idx = ((r.y + 15.).round() as usize * 760 + (r.x + 6.).round() as usize) * 4;
        bmp.pixels[idx..idx + 3].to_vec()
    };
    // Accent blue channel (0xf0 in dark mode) is on Install now, not Later.
    assert!(!sample(&plain_bmp, plain_hits[2].1).contains(&0xf0));
    assert!(sample(&plain_bmp, plain_hits[3].1).contains(&0xf0));

    // Active download starts: switches to Install anyway + Later accented default.
    dialog.reply(
        "job.event",
        &json!({"job":{"id":"job-1","state":"downloading"}}),
    );
    let (warn_bmp, warn_hits) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&warn_hits),
        vec![
            "update.close",
            "update.notes",
            "update.later",
            "update.installAnyway"
        ]
    );
    assert!(sample(&warn_bmp, warn_hits[2].1).contains(&0xf0));
    assert!(!sample(&warn_bmp, warn_hits[3].1).contains(&0xf0));
    assert!(dialog.action("update.install").is_none());

    // Active download ends: back to Install now.
    dialog.reply(
        "job.event",
        &json!({"job":{"id":"job-1","state":"completed"}}),
    );
    let (_, clear_hits) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&clear_hits),
        vec![
            "update.close",
            "update.notes",
            "update.later",
            "update.install"
        ]
    );

    // Start install -> locked Installing (no hit targets, cannot close or replace with observer).
    assert_eq!(
        dialog.action("update.install"),
        Some(("update.install".into(), json!({"force":false})))
    );
    dialog.open_progress(&hello);
    let (_, locked) = frame_sized(&mut dialog, 760, 520, true);
    assert!(locked.is_empty());
    assert!(dialog.action("update.close").is_none());
    assert!(dialog.action("update.cancel").is_none());
    assert!(dialog.action("update.later").is_none());
    assert!(dialog.visible());

    // Host busy ("Downloads...") returns to Ready with warning requiring explicit Install anyway.
    dialog.reply(
        "update.installResult",
        &json!({"ok":false,"status":"busy","error":"Downloads are active. Use Install anyway or wait for them to finish."}),
    );
    let (_, busy_hits) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&busy_hits),
        vec![
            "update.close",
            "update.notes",
            "update.later",
            "update.installAnyway"
        ]
    );
    assert_eq!(
        dialog.action("update.installAnyway"),
        Some(("update.install".into(), json!({"force":true})))
    );

    // Retryable install failure keeps explicit Install anyway consent and notes link.
    dialog.reply(
        "update.installResult",
        &json!({"ok":false,"status":"launchFailed","error":"Helper failed to start."}),
    );
    let (_, fail_hits) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&fail_hits),
        vec![
            "update.close",
            "update.notes",
            "update.close",
            "update.installAnyway"
        ]
    );

    // Retry succeeds -> Restarting (can close, survives Host shutdown disconnect).
    assert_eq!(
        dialog.action("update.installAnyway"),
        Some(("update.install".into(), json!({"force":true})))
    );
    dialog.reply(
        "update.installResult",
        &json!({"ok":true,"status":"scheduled","version":"0.9.4"}),
    );
    let (_, restarting) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(hit_ids(&restarting), vec!["update.close", "update.close"]);
    dialog.reply("disconnected", &serde_json::Value::Null);
    assert!(dialog.visible());
    let (_, still_restarting) = frame_sized(&mut dialog, 760, 520, true);
    assert_eq!(
        hit_ids(&still_restarting),
        vec!["update.close", "update.close"]
    );
    assert!(dialog.action("update.close").is_none());
    assert!(!dialog.visible());
}

#[test]
fn observer_stages_unknown_total_and_install_disconnect_render_cleanly() {
    let mut dialog = Updates::default();
    let hello = win_hello();
    dialog.open_progress(&hello);
    let (_, waiting) = frame_sized(&mut dialog, 760, 520, false);
    assert_eq!(hit_ids(&waiting), vec!["update.close", "update.close"]);

    for payload in [
        json!({"stage":"checking"}),
        json!({"stage":"downloading","version":"0.9.4","receivedBytes":512}),
        json!({"stage":"downloading","version":"0.9.4","receivedBytes":1024,"totalBytes":2048}),
        json!({"stage":"verifying"}),
        json!({"stage":"staging"}),
        json!({"stage":"installing"}),
    ] {
        dialog.reply("update.progress", &payload);
        let (_, hits) = frame_sized(&mut dialog, 760, 520, false);
        assert_eq!(hit_ids(&hits), vec!["update.close", "update.close"]);
    }

    // Disconnecting while observing installing keeps a dismissible restarting progress view.
    dialog.reply("disconnected", &serde_json::Value::Null);
    assert!(dialog.visible());
    let (_, restarting) = frame_sized(&mut dialog, 760, 520, false);
    assert_eq!(hit_ids(&restarting), vec!["update.close", "update.close"]);

    // Closing clears the restarting view; re-opening after reconnect starts clean from snapshot.
    assert!(dialog.action("update.close").is_none());
    assert!(!dialog.visible());
    dialog.reply(
        "jobs.snapshot",
        &json!({"updateProgress":{"stage":"postponed","version":"0.9.4","error":"Downloads active."}}),
    );
    dialog.open_progress(&hello);
    let (_, postponed) = frame_sized(&mut dialog, 760, 520, false);
    assert_eq!(hit_ids(&postponed), vec!["update.close", "update.close"]);
}
