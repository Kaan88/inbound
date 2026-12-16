//! Synthetic Host events and offscreen dialog frames. Requests are inspected only.
use super::tests::{hello, offer, ready};
use super::*;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::Gfx;

fn frame(u: &mut Updates, title: &str, controls: &[&str]) -> (Bitmap, Vec<Rect>) {
    assert!(u.visible());
    assert_eq!(u.message().0, title);
    let mut bitmap = Bitmap::new(800, 600);
    let mut gfx = Gfx::new();
    let mut ids = Vec::new();
    let mut areas = Vec::new();
    u.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 800., 600.),
        true,
        &mut |r, id| {
            assert!(r.w > 0. && r.h > 0. && r.right() <= 800. && r.bottom() <= 600.);
            ids.push(id.to_owned());
            areas.push(r);
        },
    );
    assert_eq!(ids, controls, "{title}");
    assert!(bitmap.pixels.iter().any(|&v| v != 0));
    (bitmap, areas)
}

#[test]
fn check_failure_retry_and_installer_only_outcomes() {
    let mut u = Updates::default();
    assert_eq!(u.open(&hello()).unwrap().0, "update.check");
    frame(
        &mut u,
        "Check for updates",
        &["update.close", "update.cancel"],
    );
    assert_eq!(u.motion.is_some(), !mdshared_ui::platform::motion_reduced());
    u.reply("update.checkResult", &json!({"ok":false,"error":"Offline"}));
    frame(
        &mut u,
        "Couldn't check for updates",
        &["update.close", "update.close", "update.check"],
    );
    assert!(u.motion.is_none());
    assert_eq!(u.action("update.check").unwrap().0, "update.check");
    u.reply(
        "update.checkResult",
        &json!({"ok":true,"status":"upToDate","availableVersion":"0.9.3"}),
    );
    let close = ["update.close", "update.close"];
    frame(&mut u, "You're up to date", &close);
    assert_eq!(u.badge(), "0.9.3 (latest)");
    assert!(u.action("update.close").is_none());
    assert_eq!(u.open(&hello()).unwrap().0, "update.check");
    u.reply("update.checkResult", &json!({"status":"notInstalled"}));
    frame(&mut u, "Updates aren't available here", &close);
    assert!(u.message().1.contains("Setup"));
    assert!(u.action("update.download").is_none());
}

const READY: [&str; 4] = [
    "update.close",
    "update.notes",
    "update.later",
    "update.install",
];
const WARN: [&str; 4] = [
    "update.close",
    "update.notes",
    "update.later",
    "update.installAnyway",
];

#[test]
fn hidden_download_retry_and_tray_progress_keep_one_manual_result() {
    let mut u = offer();
    frame(
        &mut u,
        "Update available",
        &[
            "update.close",
            "update.notes",
            "update.later",
            "update.download",
        ],
    );
    assert_eq!(u.action("update.download").unwrap().0, "update.download");
    frame(
        &mut u,
        "Downloading the update",
        &["update.close", "update.notes", "update.cancel"],
    );
    assert!(u.action("update.cancel").is_none());
    u.reply(
        "update.downloadResult",
        &json!({"ok":false,"error":"Offline"}),
    );
    assert!(!u.visible());
    assert!(u.open(&hello()).is_none());
    frame(
        &mut u,
        "Couldn't download the update",
        &[
            "update.close",
            "update.notes",
            "update.close",
            "update.download",
        ],
    );
    assert_eq!(u.action("update.download").unwrap().0, "update.download");
    assert!(u.action("update.cancel").is_none());
    let close = ["update.close", "update.close"];
    let mut frames = Vec::new();
    for received in [256, 768] {
        u.reply(
            "update.progress",
            &json!({"stage":"downloading","version":"0.9.4","receivedBytes":received,"totalBytes":1024}),
        );
        u.open_progress(&hello());
        frames.push(frame(&mut u, "Downloading the update", &close).0);
        assert!(u.action("update.download").is_none());
    }
    assert!(frames[0].pixels != frames[1].pixels);
    u.reply("update.progress", &json!({"stage":"verifying"}));
    frame(&mut u, "Verifying the update", &close);
    assert!(u.action("update.close").is_none());
    u.reply(
        "update.downloadResult",
        &json!({"ok":true,"size":1048576,"sha256":"ab".repeat(32)}),
    );
    assert!(!u.visible());
    assert!(u.action("update.install").is_none());
    assert!(u.open(&hello()).is_none());
    frame(&mut u, "Ready to install", &READY);
}

#[test]
fn live_jobs_change_warning_and_later_is_the_keyboard_default() {
    let _keyboard = crate::feedback::Feedback::default().scope(true);
    let mut u = ready();
    u.reply("job.event", &json!({"job":{"id":"a","state":"connecting"}}));
    u.reply(
        "job.event",
        &json!({"job":{"id":"a","state":"downloading"}}),
    );
    let (before, _) = frame(&mut u, "Ready to install", &WARN);
    assert_eq!(u.warning_text().1, "1 download is running.");
    assert!(u.action("update.install").is_none());
    u.reply(
        "settings.changed",
        &json!({"autoResumeUnfinishedOnStartup":false}),
    );
    let (after, areas) = frame(&mut u, "Ready to install", &WARN);
    assert!(after.pixels != before.pixels);
    assert!(u.warning_text().0.contains("stays stopped"));
    // Compare button fills away from glyphs: Later has the accent, force does not.
    let fill = |r: Rect| {
        let i = ((r.y + 15.).round() as usize * 800 + (r.x + 6.).round() as usize) * 4;
        &after.pixels[i..i + 3]
    };
    assert_ne!(fill(areas[2]), fill(areas[3]));
    assert!(fill(areas[2]).contains(&0xf0));
    {
        let _pointer = crate::feedback::Feedback::default().scope(false);
        let (pointer, _) = frame(&mut u, "Ready to install", &WARN);
        let ring_changed = |r: Rect| {
            let i = ((r.y - 3.).round() as usize * 800 + (r.x + r.w / 2.).round() as usize) * 4;
            after.pixels[i..i + 4] != pointer.pixels[i..i + 4]
        };
        assert!(ring_changed(areas[2]));
        assert!(!ring_changed(areas[3]));
    }
    u.reply(
        "job.event",
        &json!({"eventType":"removed","job":{"id":"a"}}),
    );
    frame(&mut u, "Ready to install", &READY);
    assert!(u.action("update.installAnyway").is_none());
    assert_eq!(u.action("update.later").unwrap().0, "update.defer");
    assert!(!u.visible());
}

#[test]
fn install_lock_survives_activation_and_failures_need_fresh_consent() {
    let mut u = ready();
    assert_eq!(
        u.action("update.install").unwrap().1,
        json!({"force":false})
    );
    u.open_progress(&hello());
    frame(&mut u, "Installing the update", &[]);
    assert!(u.action("update.close").is_none());
    assert!(u.visible());
    u.reply(
        "update.installResult",
        &json!({"ok":false,"status":"busy","error":"Downloads are active."}),
    );
    u.reply(
        "job.event",
        &json!({"job":{"id":"other","state":"completed"}}),
    );
    frame(&mut u, "Ready to install", &WARN);
    assert!(u.action("update.install").is_none());
    assert_eq!(
        u.action("update.installAnyway").unwrap().1,
        json!({"force":true})
    );
    u.reply(
        "update.installResult",
        &json!({"ok":false,"error":"Disk full"}),
    );
    frame(
        &mut u,
        "Couldn't install the update",
        &[
            "update.close",
            "update.notes",
            "update.close",
            "update.installAnyway",
        ],
    );
    assert_eq!(
        u.action("update.installAnyway").unwrap().0,
        "update.install"
    );
    u.reply(
        "update.installResult",
        &json!({"ok":true,"version":"0.9.4"}),
    );
    frame(
        &mut u,
        "Installing the update",
        &["update.close", "update.close"],
    );
    assert!(u.message().2.contains("starts again"));
    assert!(u.action("update.installAnyway").is_none());
}
