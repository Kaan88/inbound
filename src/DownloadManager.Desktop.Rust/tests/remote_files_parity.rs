#![cfg(windows)]

use inbound_desktop::sites::Sites;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn draw(sites: &mut Sites, bounds: Rect, scene: Option<&str>) -> Vec<(Rect, String)> {
    let mut bitmap = Bitmap::new(bounds.w as u32, bounds.h as u32);
    let mut gfx = Gfx::new();
    let mut hits = Vec::new();
    sites.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        bounds,
        true,
        &mut |rect, id| hits.push((rect, id.to_owned())),
    );
    if let Some(scene) = scene
        && std::env::var_os("INBOUND_SITES_CAPTURES").is_some()
    {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/sol-sites");
        fs::create_dir_all(&dir).unwrap();
        let output = fs::File::create(dir.join(format!("{scene}.png"))).unwrap();
        let mut png = png::Encoder::new(output, bitmap.width, bitmap.height);
        png.set_color(png::ColorType::Rgb);
        let rgb: Vec<_> = bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        let mut writer = png.write_header().unwrap();
        writer.write_image_data(&rgb).unwrap();
        writer.finish().unwrap();
    }
    hits
}

fn hit(hits: &[(Rect, String)], action: &str) -> Rect {
    hits.iter()
        .find_map(|(rect, id)| (id == action).then_some(*rect))
        .unwrap_or_else(|| panic!("Missing rendered control {action}"))
}

fn click(sites: &mut Sites, bounds: Rect, action: &str) -> Option<(String, Value)> {
    let hits = draw(sites, bounds, None);
    let target = hit(&hits, action);
    let (_, id) = hits
        .iter()
        .rev()
        .find(|(rect, _)| rect.contains(target.x + target.w / 2., target.cy()))
        .unwrap();
    assert_eq!(id, action, "Control is covered at its center");
    sites.action(id)
}

fn transfers() -> Value {
    json!({"transfers":[
        {"id":"upload","siteId":"library","siteName":"Library mirror","direction":"upload",
         "remoteFolder":"/incoming","state":"running","files":2,"filesRunning":1,
         "bytes":10000,"bytesDone":4000,"speed":900},
        {"id":"paused","siteId":"library","siteName":"Library mirror","direction":"download",
         "remoteFolder":"/incoming","state":"paused","files":1},
        {"id":"retry","siteId":"library","siteName":"Library mirror","direction":"download",
         "remoteFolder":"/incoming","state":"failed","files":1,"filesFailed":1},
        {"id":"done","siteId":"library","siteName":"Library mirror","direction":"download",
         "remoteFolder":"/incoming","state":"done","files":1,"filesDone":1}
    ]})
}

fn fixture(hello: &Value) -> Sites {
    let mut sites = Sites::default();
    let remote = json!({
        "id":"library","name":"Library mirror","kind":"webdav",
        "url":"https://library.example.invalid/dav","lastFolder":"/incoming",
        "authorizationRevision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    });
    let command = sites
        .open("remote:library", hello, std::slice::from_ref(&remote))
        .unwrap();
    assert_eq!(command.0, "sites.list");
    sites.reply("sites.listResult", &json!({"sites":[remote]}));
    assert_eq!(sites.next_command().unwrap().0, "sites.browse");
    sites.reply(
        "sites.browseResult",
        &json!({"ok":true,"path":"/incoming","listing":"one","total":2,"items":[
            {"name":"exhibit.tiff","size":8200,"modified":"2026-12-15T13:00:00Z"},
            {"name":"program.txt","size":1300}
        ]}),
    );
    assert_eq!(sites.next_command().unwrap().0, "sites.transfer.list");
    sites.reply("sites.transfer.listResult", &transfers());
    sites
}

fn local_fixture() -> Sites {
    fixture(&json!({"hostKind":"windows","capabilities":["sites"]}))
}

#[test]
fn collapsed_toolbar_pauses_without_opening_the_drawer() {
    let wide = Rect::new(0., 0., 1380., 900.);
    let compact = Rect::new(0., 0., 500., 460.);
    let mut sites = local_fixture();
    let collapsed = draw(&mut sites, wide, Some("wide-collapsed"));
    assert!(hit(&collapsed, "sites.bulk:pause").bottom() < hit(&collapsed, "sites.transfers").y);
    assert!(!collapsed.iter().any(|(_, id)| id == "sites.tab:running"));
    assert!(click(&mut sites, compact, "sites.bulk:pause").is_none());
    assert!(sites.modal());
    assert!(click(&mut sites, compact, "sites.cancel").is_none());
    assert!(sites.next_command().is_none());

    assert!(click(&mut sites, wide, "sites.bulk:pause").is_none());
    assert_eq!(
        click(&mut sites, wide, "sites.confirm").unwrap().0,
        "sites.transfer.list"
    );
    // A transfer that starts after the review was opened was not approved.
    let mut updated = transfers();
    updated["transfers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"new","siteId":"library","state":"running"}));
    sites.reply("sites.transfer.listResult", &updated);
    assert_eq!(
        sites.next_command().unwrap(),
        ("sites.transfer.pause".into(), json!({"id":"upload"}))
    );
    sites.reply("sites.transfer.result", &json!({"ok":true}));
    assert_eq!(sites.next_command().unwrap().0, "sites.transfer.list");
    updated["transfers"][0]["state"] = json!("paused");
    sites.reply("sites.transfer.listResult", &updated);
    assert!(sites.next_command().is_none());
    let after_pause = draw(&mut sites, wide, None);
    assert!(!after_pause.iter().any(|(_, id)| id == "sites.tab:running"));
    hit(&after_pause, "sites.bulk:pause");
}

#[test]
fn expanded_wide_drawer_uses_the_toolbar_pause_action() {
    let mut sites = local_fixture();
    let bounds = Rect::new(0., 0., 1380., 900.);
    assert_eq!(
        click(&mut sites, bounds, "sites.transfers").unwrap().0,
        "sites.transfer.list"
    );
    sites.reply("sites.transfer.listResult", &transfers());
    let hits = draw(&mut sites, bounds, Some("wide-expanded"));
    let pause = hit(&hits, "sites.bulk:pause");
    let drawer = hit(&hits, "sites.transfers");
    assert!(pause.bottom() < drawer.y);
    assert!(click(&mut sites, bounds, "sites.bulk:pause").is_none());
    assert!(sites.modal());
    assert_eq!(
        click(&mut sites, bounds, "sites.confirm").unwrap().0,
        "sites.transfer.list"
    );
    sites.reply("sites.transfer.listResult", &transfers());
    assert_eq!(
        sites.next_command().unwrap(),
        ("sites.transfer.pause".into(), json!({"id":"upload"}))
    );
}

#[test]
fn compact_transfer_drawer_keeps_all_bulk_actions_and_batch_rows_accessible() {
    // Approximately the workspace remaining after the rail at minimum window size.
    let bounds = Rect::new(0., 0., 500., 460.);
    let mut sites = local_fixture();
    assert_eq!(
        click(&mut sites, bounds, "sites.transfers").unwrap().0,
        "sites.transfer.list"
    );
    sites.reply("sites.transfer.listResult", &transfers());
    let hits = draw(&mut sites, bounds, Some("compact-expanded"));
    let running = hit(&hits, "sites.tab:running");
    let done = hit(&hits, "sites.tab:done");
    let row = hit(&hits, "sites.batch:get:upload");
    for op in ["pause", "resume", "retry", "clear"] {
        let button = hit(&hits, &format!("sites.bulk:{op}"));
        assert!(button.y >= running.bottom());
        assert!(button.bottom() <= row.y);
    }
    assert!(running.right() <= done.x);
    assert!(hit(&hits, "sites.batch:pause:upload").bottom() <= bounds.bottom());
    assert!(click(&mut sites, bounds, "sites.bulk:clear").is_none());
    assert!(sites.modal());
    assert!(click(&mut sites, bounds, "sites.cancel").is_none());
    assert!(sites.next_command().is_none());
    assert!(click(&mut sites, bounds, "sites.bulk:retry").is_none());
    assert_eq!(
        click(&mut sites, bounds, "sites.confirm").unwrap().0,
        "sites.transfer.list"
    );
    sites.reply("sites.transfer.listResult", &transfers());
    assert_eq!(
        sites.next_command(),
        Some(("sites.transfer.retry".into(), json!({"id":"retry"})))
    );
}

#[test]
fn partial_listing_conflict_reviews_the_rest_before_sending_one_batch() {
    let bounds = Rect::new(0., 0., 1280., 800.);
    let mut sites = fixture(&json!({
        "managed":true,"hostKind":"linux","serverName":"Print host",
        "capabilities":["sites","folders","sitesReviewGuard"]
    }));
    assert_eq!(sites.action("sites.local").unwrap().0, "folders.browse");
    sites.reply(
        "folders.browseResult",
        &json!({"ok":true,"path":"/staging","parent":"/","truncated":true,"files":[
            {"name":"exhibit.tiff","size":5600,"modified":"2026-12-09T18:00:00Z"}
        ]}),
    );
    for id in ["sites.pick:0", "sites.pick:1", "sites.download"] {
        assert!(click(&mut sites, bounds, id).is_none());
    }
    assert!(sites.modal());
    let hits = draw(&mut sites, bounds, Some("partial-listing-conflict"));
    assert!(hit(&hits, "sites.all").y > hit(&hits, "sites.keepBoth").y);
    assert!(click(&mut sites, bounds, "sites.keepBoth").is_none());
    assert!(click(&mut sites, bounds, "sites.all").is_none());
    let (kind, request) = click(&mut sites, bounds, "sites.continue").unwrap();
    assert_eq!(kind, "sites.transfer.start");
    assert_eq!(request["direction"], "download");
    assert_eq!(request["remoteFolder"], "/incoming");
    assert_eq!(request["localFolder"], "/staging");
    assert_eq!(request["conflict"], "keepBoth");
    assert_eq!(
        request["names"],
        json!([
            {"name":"exhibit.tiff","isFolder":false},
            {"name":"program.txt","isFolder":false}
        ])
    );
    sites.reply("sites.transfer.result", &json!({"ok":true}));
    assert_eq!(sites.next_command().unwrap().0, "sites.transfer.list");
    sites.reply("sites.transfer.listResult", &transfers());
    assert!(sites.next_command().is_none());
}
