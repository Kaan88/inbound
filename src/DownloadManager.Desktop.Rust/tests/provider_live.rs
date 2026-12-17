#![cfg(windows)]

use inbound_desktop::provider::Provider;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

const BOUNDS: Rect = Rect::new(0., 0., 1280., 800.);

fn render(provider: &mut Provider) -> (Bitmap, Vec<String>) {
    let mut bitmap = Bitmap::new(BOUNDS.w as u32, BOUNDS.h as u32);
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut hits = Vec::new();
    provider.draw(&mut painter, BOUNDS, true, &mut |_, id| {
        hits.push(id.to_owned())
    });
    (bitmap, hits)
}

fn has(hits: &[String], id: &str) -> bool {
    hits.iter().any(|hit| hit == id)
}

// Dispatch only commands exposed by the rendered UI and only to its in-memory
// handler. There is no IPC transport, network, or account state behind the fixture.
fn click(provider: &mut Provider, id: &str) -> Option<(String, Value)> {
    let (_, hits) = render(provider);
    assert!(has(&hits, id), "missing control: {id}");
    provider.action(id)
}

fn account(provider: &mut Provider) -> (String, Value) {
    provider.reply(
        "remote.account.result",
        &json!({"ok":true,"accounts":[{
            "provider":"torbox","providerName":"TorBox","hasKey":true,
            "plan":"Pro","itemKinds":["torrents","webdl","usenet"],
            "capabilities":["account","catalog","hosterList"]
        }]}),
    );
    provider.action("provider.next").unwrap()
}

fn item(id: usize, kind: &str, cached: bool) -> Value {
    json!({
        "provider":"torbox","kind":kind,"itemId":id.to_string(),
        "name":format!("Fixture archive {id}"),"cached":cached,
        "stage":"ready","size":6144,"fileCount":3,
        "createdAt":"2026-12-07T15:00:00Z",
        "files":[
            {"fileId":"a","relativePath":"archive/a.iso","size":1024,"selectable":true},
            {"fileId":"b","relativePath":"archive/b.txt","size":2048,"selectable":true},
            {"fileId":"c","relativePath":"archive/c.bin","size":3072,"infected":true,"selectable":false}
        ]
    })
}

fn page(provider: &mut Provider, offset: usize, more: bool, items: &[Value]) {
    provider.reply(
        "remote.item.result",
        &json!({"ok":true,"items":items,"offset":offset,"limit":50,"hasMore":more}),
    );
}

#[test]
fn catalog_pages_tabs_and_hosters_use_read_only_requests() {
    let mut ui = Provider::default();
    let job = json!({"id":"fixture-job","provider":"torbox","kind":"torrents","itemId":"1",
        "state":"localStarted","destination":"/fixture"});
    let request = ui.open("torbox", &json!({"capabilities":["remote"]}), &[job]);
    assert_eq!(request.unwrap().0, "remote.account.get");
    assert_eq!(
        account(&mut ui),
        (
            "remote.item.get".into(),
            json!({"provider":"torbox","kind":"torrents",
            "includeFiles":true,"fresh":false,"offset":0,"limit":50})
        )
    );

    let first_page: Vec<_> = (0..50)
        .map(|i| item(i, "torrents", i.is_multiple_of(2)))
        .collect();
    page(&mut ui, 0, true, &first_page);
    assert_eq!(click(&mut ui, "provider.more").unwrap().1["offset"], 50);

    // An old first page must not render over the outstanding second page.
    page(&mut ui, 0, true, &first_page);
    assert!(!has(&render(&mut ui).1, "provider.tab:1"));
    page(&mut ui, 50, false, &[item(50, "torrents", true)]);
    assert!(!has(&render(&mut ui).1, "provider.more"));

    click(&mut ui, "provider.filter:1");
    let (_, cached) = render(&mut ui);
    assert!(has(&cached, "provider.row:0"));
    assert!(!has(&cached, "provider.row:1"));
    click(&mut ui, "provider.filter:2");
    let (_, linked) = render(&mut ui);
    assert!(!has(&linked, "provider.row:0"));
    assert!(has(&linked, "provider.row:1"));
    click(&mut ui, "provider.filter:0");

    for (tab, kind) in [("provider.tab:1", "webdl"), ("provider.tab:2", "usenet")] {
        let (request, body) = click(&mut ui, tab).unwrap();
        assert_eq!(request, "remote.item.get");
        assert_eq!(body["kind"], kind);
        assert_eq!(body["offset"], 0);
        page(&mut ui, 0, false, &[item(0, kind, true)]);
        assert!(has(&render(&mut ui).1, "provider.row:0"));
    }
    assert!(click(&mut ui, "provider.tab:0").is_none());

    let (catalog, _) = render(&mut ui);
    assert_eq!(
        click(&mut ui, "provider.hosters").unwrap().0,
        "remote.hosters"
    );
    ui.reply(
        "remote.hostersResult",
        &json!({"ok":true,"provider":"torbox","hosters":[
            {"name":"Fixture cloud","available":true,"dailyLinkLimit":50,"dailyLinksUsed":2},
            {"name":"Fixture mirror","available":false,"note":"Maintenance"}
        ]}),
    );
    let (all, hits) = render(&mut ui);
    assert!(!has(&hits, "provider.row:0"));
    assert!(click(&mut ui, "provider.down").is_none());
    assert!(all.pixels != render(&mut ui).0.pixels);
    assert_eq!(
        click(&mut ui, "provider.reload").unwrap().0,
        "remote.hosters"
    );
    ui.reply(
        "remote.hostersResult",
        &json!({"ok":true,"provider":"torbox","hosters":[
            {"name":"Fixture mirror","available":true}
        ]}),
    );
    assert!(click(&mut ui, "provider.close").is_none());
    assert!(catalog.pixels != render(&mut ui).0.pixels); // The hoster count is now known.
    assert!(has(&render(&mut ui).1, "provider.row:0"));
}

#[test]
fn catalog_refresh_does_not_reset_explicit_choices_after_missing_files() {
    let mut ui = Provider::default();
    ui.open("torbox", &Value::Null, &[]).unwrap();
    account(&mut ui);
    let listed = [item(0, "torrents", true)];
    page(&mut ui, 0, false, &listed);

    click(&mut ui, "provider.none");
    click(&mut ui, "provider.fold:0");
    assert!(!has(&render(&mut ui).1, "provider.tick:1"));
    click(&mut ui, "provider.fold:0");
    click(&mut ui, "provider.tick:1");
    assert!(has(&render(&mut ui).1, "provider.selected"));
    assert!(!has(&render(&mut ui).1, "provider.tick:3"));

    // The provider can return a row while its metadata is unavailable,
    // followed by a complete file list on the next manual refresh.
    let mut incomplete = listed.clone();
    incomplete[0]["files"] = json!([]);
    incomplete[0]["stage"] = json!("metadataPending");
    for items in [&incomplete, &listed] {
        let (request, body) = click(&mut ui, "provider.refresh").unwrap();
        assert_eq!(request, "remote.account.get");
        assert_eq!(body["refresh"], true);
        assert_eq!(account(&mut ui).1["fresh"], true);
        page(&mut ui, 0, false, items);
    }

    // Inspect the generated request locally; it is never sent to a Host.
    let (request, body) = click(&mut ui, "provider.selected").unwrap();
    assert_eq!(request, "remote.add");
    assert_eq!(body["selection"], "chosen");
    assert_eq!(body["fileIds"], json!(["a"]));
}

#[test]
fn waiting_choice_refresh_exposes_only_safe_files_and_keeps_explicit_none() {
    let mut ui = Provider::default();
    let job = json!({"id":"fixture-job","provider":"torbox","kind":"torrents",
        "state":"waiting","selectionMode":"askWhenReady","name":"Fixture archive"});
    let (request, body) = ui
        .open(
            "provider:waiting:choose:fixture-job",
            &Value::Null,
            std::slice::from_ref(&job),
        )
        .unwrap();
    assert_eq!(request, "remote.files");
    assert_eq!(body["jobId"], "fixture-job");

    ui.reply(
        "remote.filesResult",
        &json!({"ok":true,"pending":true,"files":[]}),
    );
    assert!(!has(&render(&mut ui).1, "provider.selected"));
    assert!(has(&render(&mut ui).1, "provider.download"));
    let mut ready = job;
    ready["state"] = json!("awaitingSelection");
    ui.reply("remote.changed", &json!({"change":"updated","job":ready}));
    assert!(!has(&render(&mut ui).1, "provider.download"));

    assert_eq!(click(&mut ui, "provider.reload").unwrap().0, "remote.files");
    let files = item(0, "torrents", true)["files"].clone();
    let listing = json!({"ok":true,"pending":false,"files":files});
    ui.reply("remote.filesResult", &listing);
    assert!(has(&render(&mut ui).1, "provider.selected"));
    assert!(!has(&render(&mut ui).1, "provider.tick:3"));
    click(&mut ui, "provider.none");

    assert_eq!(click(&mut ui, "provider.reload").unwrap().0, "remote.files");
    ui.reply(
        "remote.filesResult",
        &json!({"ok":false,"error":"Fixture service temporarily unavailable"}),
    );
    assert!(!has(&render(&mut ui).1, "provider.selected"));
    assert_eq!(click(&mut ui, "provider.reload").unwrap().0, "remote.files");
    ui.reply("remote.filesResult", &listing);
    assert!(!has(&render(&mut ui).1, "provider.selected"));
    click(&mut ui, "provider.cancel");
    assert!(!ui.visible());
}
