#![cfg(windows)]

use std::{collections::HashSet, fs, path::PathBuf};

use inbound_desktop::{options::Options, queues::Queues};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

fn frame(
    width: u32,
    height: u32,
    scale: f32,
    name: &str,
    draw: impl FnOnce(&mut Painter<'_>, Rect, &mut dyn FnMut(Rect, &str)),
) -> HashSet<String> {
    let mut bitmap = Bitmap::new(
        (width as f32 * scale) as u32,
        (height as f32 * scale) as u32,
    );
    let mut gfx = Gfx::new();
    let bounds = Rect::new(0., 0., width as f32, height as f32);
    let mut hits = HashSet::new();
    draw(
        &mut Painter::new(&mut bitmap, &mut gfx, scale),
        bounds,
        &mut |rect, id| {
            assert!(rect.w > 0. && rect.h > 0.);
            assert!(rect.x >= 0. && rect.y >= 0.);
            assert!(rect.right() <= bounds.right() && rect.bottom() <= bounds.bottom());
            hits.insert(id.to_owned());
        },
    );
    if let Some(dir) = std::env::var_os("INBOUND_SETTINGS_PARITY_OUTPUT") {
        let dir = PathBuf::from(dir);
        fs::create_dir_all(&dir).unwrap();
        let mut png = png::Encoder::new(
            fs::File::create(dir.join(format!("{name}.png"))).unwrap(),
            bitmap.width,
            bitmap.height,
        );
        png.set_color(png::ColorType::Rgb);
        let rgb: Vec<_> = bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        png.write_header().unwrap().write_image_data(&rgb).unwrap();
    }
    hits
}

fn hello() -> Value {
    json!({
        "hostKind": "windows",
        "capabilities": ["jobs", "settings", "settingsCompareAndSwap", "queueIdentity",
            "queueConditionalMove", "completionActions", "programSettings", "sites", "torrents"]
    })
}

fn settings() -> Value {
    json!({
        "revision": 17,
        "defaultQueueId": 1,
        "queues": [{
            "id": 1, "name": "Main queue", "generation":"10000000-0000-4000-8000-000000000001",
            "order": 0, "isRunning": true, "maxConcurrentDownloads": 3,
            "quotaEnabled": false, "quotaBytes": 209715200, "quotaWindowHours": 5
        }, {
            "id": 2, "name": "Night queue", "generation":"10000000-0000-4000-8000-000000000002",
            "order": 1, "maxConcurrentDownloads": 1, "quotaEnabled": true,
            "quotaBytes": 53_687_091_200_u64, "quotaWindowHours": 24, "quotaBytesUsed": 1048576
        }],
        "schedules": [{
            "id": "20000000-0000-4000-8000-000000000001",
            "queueId": 2, "name": "Night downloads", "kind": "daily",
            "startTime": "01:00", "stopTime": "07:00", "enabled": true,
            "days": "Mon,Tue,Wed,Thu,Fri,Sat,Sun", "timedStartEnabled": true,
            "siteTransfers": true
        }],
        "proxy": {"mode":"none"},
        "launchAtStartup":true, "autoResumeUnfinishedOnStartup":true, "theme":"Dark",
        "browserIntegrationEnabled":true, "closeWindowCompletely":false
    })
}

#[test]
fn scheduler_narrow_schedule_can_clear_stop_time_and_apply() {
    let mut scheduler = Queues::default();
    let mut saved = settings();
    scheduler.open("scheduler", &hello(), &saved, &[]);
    scheduler.action("queue.select:1");
    for (width, height, scale, dark, name) in [
        (1600, 1000, 1., true, "scheduler"),
        (520, 690, 1.5, false, "scheduler-narrow-light"),
    ] {
        let hits = frame(width, height, scale, name, |p, r, hit| {
            scheduler.draw(p, r, dark, hit)
        });
        assert!(
            hits.contains("queue.clearStop"),
            "Clear stop time is clipped in {name}"
        );
        assert!(hits.contains("queue.tab:limits"));
        assert!(!hits.contains("queue.save"));
    }
    assert!(scheduler.action("queue.clearStop").is_none());
    let hits = frame(
        520,
        690,
        1.5,
        "scheduler-narrow-light-draft",
        |p, r, hit| {
            scheduler.draw(p, r, false, hit);
        },
    );
    assert!(hits.contains("queue.save"));
    let (kind, request) = scheduler.action("queue.save").unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(request["expectedRevision"], 17);
    assert_eq!(request["settings"]["schedules"][0]["startTime"], "01:00");
    assert!(request["settings"]["schedules"][0]["stopTime"].is_null());
    saved["revision"] = json!(18);
    saved["schedules"][0]["stopTime"] = Value::Null;
    scheduler.reply("settings.result", &json!({"ok":true, "settings":saved}));
    scheduler.action("queue.tab:limits");
    assert!(
        frame(1600, 1000, 1., "scheduler--limits", |p, r, hit| {
            scheduler.draw(p, r, true, hit);
        })
        .contains("queue.quota")
    );
}

#[test]
fn options_proxy_navigation_preserves_a_draft_through_fixture_apply() {
    let mut options = Options::default();
    let mut saved = settings();
    options.open(&hello(), &saved, false);
    let draw = |options: &mut Options, name| {
        frame(1600, 1000, 1., name, |p, r, hit| {
            options.draw(p, r, true, hit)
        })
    };
    let general = draw(&mut options, "options-local");
    assert!(general.contains("options.page:4"));
    assert!(!general.contains("options.apply"));
    options.action("options.page:4");
    let no_proxy = draw(&mut options, "options-local--proxy");
    assert!(no_proxy.contains("options.choose:proxy.mode:system"));
    assert!(!no_proxy.contains("options.combo:proxy.scheme"));
    options.action("options.choose:proxy.mode:system");
    options.action("options.page:0");
    assert!(draw(&mut options, "options-draft").contains("options.apply"));
    options.action("options.page:4");
    assert_eq!(options.action("options.apply").unwrap().0, "settings.get");
    options.reply("settings.result", &json!({"ok":true, "settings":saved}));
    let (kind, update) = options.take_request().unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(update["expectedRevision"], 17);
    assert_eq!(update["settings"]["proxy"]["mode"], "system");
    saved["revision"] = json!(18);
    saved["proxy"]["mode"] = json!("system");
    options.reply("settings.result", &json!({"ok":true, "settings":saved}));
    assert!(!draw(&mut options, "options-proxy-saved").contains("options.apply"));
}
