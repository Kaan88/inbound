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
        let mut list = List::default();
        list.archive_actions = true; // Matches the test Host's archives capability.
        list.torrents = active == "tor" || active.starts_with("tor:");
        list.reconcile(rows);
        let area = shell::draw_with_banners(&mut p, WINDOW, &state, &mut hit, |p, rest, hit| {
            filters::draw_with_counts(p, rest, active, rows, &list, true, counts, hit)
        });
        let body = area;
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
            .find(|(r, key)| key == id && (r.x < self.body.x && r.y >= self.body.y) == rail)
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
        let id = format!("{}:{key}", if rail { "nav" } else { "chip" });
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
    for (row, pause, resume, remove_completed) in [
        ("row:b", false, true, false),
        ("row:c", false, false, true),
        ("row:a", true, false, false),
    ] {
        let action = hits.iter().find(|k| *k == row).unwrap();
        assert!(list.activate(action, &jobs, false, false));
        hits = render(&mut list);
        assert_eq!(hits.iter().any(|k| k == "stop"), pause);
        assert_eq!(hits.iter().any(|k| k == "resume"), resume);
        assert_eq!(
            hits.iter().any(|k| k == filters::REMOVE_COMPLETED),
            remove_completed
        );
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

#[test]
fn torbox_waiting_count_stays_visible_at_default_width() {
    for scale in [1., 1.5] {
        let paint = |count| {
            let bounds = Rect::new(0., 0., 1280., 800.);
            let mut bitmap = Bitmap::new((1280. * scale) as u32, (800. * scale) as u32);
            let state = Shell {
                counts: &[("waitTB", count)],
                ..Default::default()
            };
            shell::draw(
                &mut Painter::new(&mut bitmap, &mut Gfx::new(), scale),
                bounds,
                &state,
                &mut |_, _| {},
            );
            bitmap.pixels
        };
        assert!(paint(123) != paint(124), "hidden waiting count at {scale}");
    }
}

#[test]
fn rail_vectors_have_distinct_colors_and_fit_their_slots() {
    let mut bitmap = Bitmap::new(1600, 1100);
    let mut hits = Vec::new();
    let state = Shell {
        dark: true,
        active: "all",
        enabled: Some(&|_| true),
        categories: &[
            "Compressed",
            "Documents",
            "Music",
            "Programs",
            "Video",
            "Other",
        ],
        remotes: &[shell::Remote {
            id: "drive",
            name: "drive",
            kind: "Drive",
            tone: shell::Tone::Ok,
            ..Default::default()
        }],
        counts: &[("all", 60), ("unf:active", 4), ("tor:downloading", 2)],
        ..Default::default()
    };
    let body = shell::draw(
        &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
        WINDOW,
        &state,
        &mut |r, id| hits.push((r, id.to_owned())),
    );
    if let Some(path) = std::env::var_os("INBOUND_RAIL_PNG") {
        let mut encoder = png::Encoder::new(
            std::fs::File::create(path).unwrap(),
            body.x as u32,
            body.h as u32,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let pixels: Vec<_> = bitmap
            .pixels
            .chunks_exact(bitmap.width as usize * 4)
            .skip(body.y as usize)
            .take(body.h as usize)
            .flat_map(|row| {
                row[..body.x as usize * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0]])
            })
            .collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }

    let blue = [104, 179, 246];
    let amber = [255, 182, 76];
    let purple = [186, 156, 219];
    let green = [128, 207, 133];
    let red = [245, 123, 120];
    for (key, x, ink) in [
        ("cat:Compressed", 37, amber),
        ("cat:Documents", 37, blue),
        ("cat:Music", 37, purple),
        ("cat:Programs", 37, green),
        ("cat:Video", 37, red),
        ("cat:Other", 37, [168; 3]),
        ("unf:active", 37, blue),
        ("unf:queued", 37, amber),
        ("unf:failed", 37, red),
        ("completed", 22, green),
        ("tor", 36, purple),
        ("tor:downloading", 37, blue),
        ("tor:seeding", 37, green),
        ("tor:stopped", 37, amber),
        ("extractions", 22, blue),
        ("queues", 22, [168; 3]),
        ("torbox", 22, blue),
        ("waitTB", 22, blue),
    ] {
        let id = format!("nav:{key}");
        let y = hits
            .iter()
            .find(|(r, k)| *k == id && r.x < body.x)
            .unwrap()
            .0
            .cy() as usize;
        let mut bounds = (x + 9, y + 9, x - 9, y - 9);
        let mut colored = 0;
        for row in y - 9..y + 9 {
            for col in x - 9..x + 9 {
                let i = (row * bitmap.width as usize + col) * 4;
                let p = &bitmap.pixels[i..i + 3];
                if [p[2], p[1], p[0]]
                    .iter()
                    .zip(ink)
                    .all(|(a, b)| a.abs_diff(b) < 48)
                {
                    colored += 1;
                    bounds = (
                        bounds.0.min(col),
                        bounds.1.min(row),
                        bounds.2.max(col),
                        bounds.3.max(row),
                    );
                }
            }
        }
        assert!(
            colored >= 8 && bounds.2 >= bounds.0 + 7 && bounds.3 >= bounds.1 + 5,
            "{key}: {colored} ink pixels at {bounds:?}"
        );
    }
}

#[test]
fn rail_queues_show_running_and_stopped_dots_at_100_and_150() {
    let queues = [
        (0, "queue:0:g0".to_owned(), "Main".to_owned()),
        (7, "queue:7:g7".to_owned(), "Night".to_owned()),
    ];
    let green = [0x5d_u8, 0xc8, 0x79];
    let muted = [0xa3_u8, 0xa3, 0xa3];
    let amber = [0xff_u8, 0xb6, 0x4c];
    let count_matching = |bitmap: &Bitmap, rect: Rect, scale: f32, target: [u8; 3], tol: u8| {
        let cx = ((rect.x + 16.) * scale).round() as usize;
        let cy = (rect.cy() * scale).round() as usize;
        let rad = (6. * scale).ceil() as usize;
        let mut hits = 0usize;
        for row in cy.saturating_sub(rad)..(cy + rad).min(bitmap.height as usize) {
            for col in cx.saturating_sub(rad)..(cx + rad).min(bitmap.width as usize) {
                let i = (row * bitmap.width as usize + col) * 4;
                let p = [bitmap.pixels[i + 2], bitmap.pixels[i + 1], bitmap.pixels[i]];
                if p.iter().zip(target).all(|(a, b)| a.abs_diff(b) < tol) {
                    hits += 1;
                }
            }
        }
        hits
    };
    for scale in [1.0_f32, 1.5] {
        for via_running_list in [true, false] {
            let bounds = Rect::new(0., 0., 1280., 800.);
            let mut bitmap = Bitmap::new((bounds.w * scale) as u32, (bounds.h * scale) as u32);
            let mut hits = Vec::new();
            let state = Shell {
                dark: true,
                active: "all",
                enabled: Some(&|_| true),
                queues: &queues,
                running_queues: if via_running_list { &[0] } else { &[] },
                queue: if via_running_list {
                    None
                } else {
                    Some(("Main", "queueStop:0-g0:Main", true))
                },
                counts: &[("queue:0:g0", 3), ("queue:7:g7", 2)],
                ..Default::default()
            };
            let body = shell::draw(
                &mut Painter::new(&mut bitmap, &mut Gfx::new(), scale),
                bounds,
                &state,
                &mut |r, id| hits.push((r, id.to_owned())),
            );
            let main = hits
                .iter()
                .find(|(r, id)| id == "nav:queue:0:g0" && r.x < body.x)
                .unwrap()
                .0;
            let night = hits
                .iter()
                .find(|(r, id)| id == "nav:queue:7:g7" && r.x < body.x)
                .unwrap()
                .0;
            assert!(
                count_matching(&bitmap, main, scale, green, 28) >= (12. * scale * scale) as usize,
                "running queue missing green dot at scale {scale} (via_running_list={via_running_list})"
            );
            assert_eq!(
                count_matching(&bitmap, main, scale, amber, 28),
                0,
                "running queue should render dot instead of amber clock at scale {scale}"
            );
            assert_eq!(
                count_matching(&bitmap, night, scale, green, 28),
                0,
                "stopped queue must not render green dot at scale {scale}"
            );
            assert!(
                count_matching(&bitmap, night, scale, muted, 28) >= (12. * scale * scale) as usize,
                "stopped queue missing muted dot at scale {scale}"
            );
            assert_eq!(
                count_matching(&bitmap, night, scale, amber, 28),
                0,
                "stopped queue should render dot instead of amber clock at scale {scale}"
            );
        }
    }
}
