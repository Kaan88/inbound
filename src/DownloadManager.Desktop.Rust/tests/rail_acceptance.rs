#![cfg(windows)]

use inbound_desktop::{
    desktop::Desktop,
    filters,
    ipc::Update,
    list::{self, List},
    shell::{self, Shell},
};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

const WINDOW: Rect = Rect::new(0., 0., 1600., 1100.);

fn desktop(jobs: &[Value]) -> Desktop {
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["archives","torrents"]}),
        snapshot: json!({"jobs":jobs,"settings":{"torrentsEnabled":true}}),
    });
    ui
}

struct Frame {
    actual: Bitmap,
    expected: Bitmap,
    hits: Vec<(Rect, String)>,
    body: Rect,
}

impl Frame {
    // Desktop keeps its hit map private. Render the production components with
    // independently specified counts and visible rows, then check the same
    // rectangles in the composed Desktop before dispatching their actions.
    fn draw(ui: &mut Desktop, active: &str, counts: &[(&str, usize)], rows: &[Value]) -> Self {
        let bitmap = || Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        let mut actual = bitmap();
        let mut expected = bitmap();
        let mut gfx = Gfx::new();
        ui.draw(&mut Painter::new(&mut actual, &mut gfx, 1.), WINDOW);
        let mut p = Painter::new(&mut expected, &mut gfx, 1.);
        let mut hits = Vec::new();
        let mut hit = |r, id: &str| hits.push((r, id.to_owned()));
        let categories = filters::categories(&Value::Null);
        let state = Shell {
            dark: true,
            active,
            counts,
            categories: &categories.iter().map(String::as_str).collect::<Vec<_>>(),
            enabled: Some(&|_| true),
            ..Default::default()
        };
        let body = shell::draw(&mut p, WINDOW, &state, &mut hit);
        let mut list = List::default();
        list.torrents = active == "tor" || active.starts_with("tor:");
        list.reconcile(rows);
        let area =
            filters::draw_with_counts(&mut p, body, active, rows, &list, true, counts, &mut hit);
        if rows.is_empty() {
            inbound_desktop::workspace::draw(&mut p, area, "no-matches", true, &mut hit);
        } else {
            list::draw(&mut p, area, &mut list, rows, true, &mut hit);
        }
        let frame = Self {
            actual,
            expected,
            hits,
            body,
        };
        frame.check(area, active);
        frame
    }

    fn check(&self, r: Rect, label: &str) {
        for y in r.y.ceil() as usize..r.bottom() as usize {
            let start = (y * self.actual.width as usize + r.x.ceil() as usize) * 4;
            let end = (y * self.actual.width as usize + r.right() as usize) * 4;
            assert!(
                self.actual.pixels[start..end] == self.expected.pixels[start..end],
                "{label}: unexpected paint at y={y}, bounds {r:?}"
            );
        }
    }

    fn target(&self, id: &str, rail: bool) -> &str {
        let (r, _) = self
            .hits
            .iter()
            .find(|(r, key)| key == id && (r.x < self.body.x) == rail)
            .unwrap_or_else(|| panic!("missing {id}, rail={rail}"));
        self.check(*r, id);
        let (_, top) = self
            .hits
            .iter()
            .rev()
            .find(|(b, _)| b.contains(r.cx(), r.cy()))
            .unwrap();
        assert_eq!(top, id);
        top
    }
}

#[test]
fn chips_and_rail_show_the_same_rows_and_global_counts() {
    let jobs: Vec<_> = [
        "queued",
        "connecting",
        "downloading",
        "retryWaiting",
        "verifying",
        "paused",
        "completed",
        "failed",
        "cancelled",
    ]
    .map(|state| json!({"id":state,"fileName":format!("{state}.bin"),"state":state}))
    .into();
    let counts = [
        ("all", 9),
        ("unf", 7),
        ("unf:active", 4),
        ("unf:queued", 2),
        ("attention", 1),
        ("unf:failed", 1),
        ("completed", 1),
    ];
    let mut ui = desktop(&jobs);
    let mut frame = Frame::draw(&mut ui, "all", &counts, &jobs);
    for (key, rail, indices) in [
        ("unf:active", false, &[1, 2, 3, 4][..]),
        ("unf:queued", true, &[0, 5]),
        ("attention", false, &[7]),
        ("completed", true, &[6]),
        ("unf:queued", false, &[0, 5]),
        ("unf:failed", true, &[7]),
        ("unf:active", true, &[1, 2, 3, 4]),
        ("all", false, &[0, 1, 2, 3, 4, 5, 6, 7, 8]),
    ] {
        let id = format!("nav:{key}");
        ui.command(frame.target(&id, rail));
        let rows: Vec<_> = indices.iter().map(|&i: &usize| jobs[i].clone()).collect();
        frame = Frame::draw(&mut ui, key, &counts, &rows);
        frame.target(&id, rail);
    }
}

#[test]
fn torrent_extras_follow_membership_and_keep_only_the_selected_empty_view() {
    let jobs = [
        json!({"id":"a","fileName":"a.iso","state":"downloading","bytesPerSecond":100,"torrent":{}}),
        json!({"id":"b","fileName":"b.iso","state":"connecting","torrent":{"hasMetadata":true,"awaitingFileChoice":true}}),
        json!({"id":"c","fileName":"c.iso","state":"completed","torrent":{}}),
        json!({"id":"d","fileName":"d.iso","state":"failed","torrent":{}}),
        json!({"id":"e","fileName":"e.iso","state":"completed","torrent":{"seeding":true}}),
        json!({"id":"f","fileName":"f.iso","state":"cancelled","torrent":{"hasMetadata":true,"awaitingFileChoice":true}}),
    ];
    let counts = [
        ("all", 6),
        ("tor", 6),
        ("tor:active", 1),
        ("tor:files", 1),
        ("tor:completed", 1),
        ("tor:errored", 1),
        ("tor:seeding", 1),
        ("unf:active", 2),
        ("unf:queued", 0),
        ("attention", 1),
    ];
    let mut ui = desktop(&jobs);
    let mut frame = Frame::draw(&mut ui, "all", &counts, &jobs);
    for (i, key) in [
        "tor:active",
        "tor:files",
        "tor:completed",
        "tor:errored",
        "tor:seeding",
    ]
    .iter()
    .enumerate()
    {
        let id = format!("nav:{key}");
        ui.command(frame.target(&id, true));
        frame = Frame::draw(&mut ui, key, &counts, &jobs[i..=i]);
        frame.target(&id, true);
        assert!(
            !frame
                .hits
                .iter()
                .any(|(_, k)| matches!(k.as_str(), "nav:tor:checking" | "nav:tor:stalled"))
        );
    }
    ui.command(frame.target("nav:tor:active", true));
    ui.search("missing");
    let empty = Frame::draw(&mut ui, "tor:active", &counts, &[]);
    empty.target("nav:tor:active", true);

    let mut ui = desktop(&[]);
    ui.filter("tor:active");
    let zero = [
        ("tor:active", 0),
        ("tor", 0),
        ("tor:downloading", 0),
        ("tor:seeding", 0),
        ("tor:stopped", 0),
    ];
    let empty = Frame::draw(&mut ui, "tor:active", &zero, &[]);
    empty.target("nav:tor:active", true);
    ui.command(empty.target("nav:tor", true));
    let root = Frame::draw(&mut ui, "tor", &zero, &[]);
    let children: Vec<_> = root
        .hits
        .iter()
        .filter_map(|(_, k)| k.strip_prefix("nav:tor:"))
        .collect();
    assert_eq!(children, ["downloading", "seeding", "stopped"]);
}

#[test]
fn password_rail_opens_the_locked_rows_inline_prompt() {
    let jobs = [
        json!({"id":"locked","fileName":"locked.zip","state":"completed","archive":{
            "id":"set","jobIds":["locked"],"name":"locked.zip","state":"failed",
            "failureKind":"wrongPassword","needsPassword":true}}),
        json!({"id":"ok","fileName":"ok.zip","state":"completed"}),
    ];
    let counts = [
        ("all", 2),
        ("attention", 1),
        ("pwd", 1),
        ("unf:active", 0),
        ("unf:queued", 0),
    ];
    let mut ui = desktop(&jobs);
    ui.broadcast("archive.listResult", json!({"sets":[jobs[0]["archive"]]}));
    ui.command("archive.dismiss:set");
    let all = Frame::draw(&mut ui, "all", &counts, &jobs);
    ui.command(all.target("nav:pwd", true));
    let locked = Frame::draw(&mut ui, "pwd", &counts, &jobs[..1]);
    locked.target("nav:pwd", true);
    ui.command(locked.target("password:locked", false));
    let mut prompt = Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
    ui.draw(&mut Painter::new(&mut prompt, &mut Gfx::new(), 1.), WINDOW);
    let bar = locked.body.y as usize * 1600 * 4..(locked.body.y as usize + 34) * 1600 * 4;
    assert!(prompt.pixels[bar.clone()] != locked.actual.pixels[bar]);
    ui.command("archive.close");
    Frame::draw(&mut ui, "pwd", &counts, &jobs[..1]);
}

#[test]
fn selected_row_actions_and_torrent_children_follow_rendered_targets() {
    let jobs = [
        json!({"id":"a","fileName":"a.iso","state":"downloading","canPause":true,
            "torrent":{"hasMetadata":true,"fileCount":2}}),
        json!({"id":"b","fileName":"b.iso","state":"paused","canResume":true,"torrent":{}}),
        json!({"id":"c","fileName":"c.iso","state":"completed","torrent":{}}),
    ];
    let mut list = List::default();
    list.torrents = true;
    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(1600, 1100);
    let mut render = |list: &mut List| {
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut keys = Vec::new();
        let mut hit = |_: Rect, id: &str| keys.push(id.to_owned());
        let area = filters::draw(&mut p, WINDOW, "tor", &jobs, list, true, &mut hit);
        list::draw(&mut p, area, list, &jobs, true, &mut hit);
        keys
    };
    let mut hits = render(&mut list);
    for (row, pause, resume) in [
        ("row:b", false, true),
        ("row:c", false, false),
        ("row:a", true, false),
    ] {
        let action = hits.iter().find(|k| *k == row).unwrap();
        assert!(list.activate(action, &jobs, false, false));
        hits = render(&mut list);
        assert_eq!(hits.iter().any(|k| k == "stop"), pause);
        assert_eq!(hits.iter().any(|k| k == "resume"), resume);
        assert!(hits.iter().any(|k| k == "delete"));
    }
    let expand = hits.iter().find(|k| *k == "torrent-expand:a").unwrap();
    assert!(list.activate(expand, &jobs, false, false));
    assert_eq!(list.torrent_reads(&jobs), ["a"]);
    list.track_torrent_read("a", Some("read".into()));
    assert!(list.torrent_reply(
        "read",
        &json!({"ok":true,"files":[
        {"index":0,"path":"readme.txt","size":123,"wanted":true},
        {"index":1,"path":"license.txt","size":234,"wanted":true}]})
    ));
    let expanded = render(&mut list);
    for child in ["torrent-file:a:0", "torrent-file:a:1"] {
        let action = expanded.iter().find(|k| *k == child).unwrap();
        assert!(list.activate(action, &jobs, false, false));
        // File focus routes commands to the parent download.
        assert_eq!(list.focused_torrent_file(), Some("a"));
    }
    assert!(list.activate(expand, &jobs, false, false));
    assert!(
        !render(&mut list)
            .iter()
            .any(|k| k.starts_with("torrent-file:"))
    );
}
