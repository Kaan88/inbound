use inbound_desktop::provider::{Provider, catalog_job, list_targets};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

fn render(p: &mut Provider) -> Vec<String> {
    let mut bitmap = Bitmap::new(1300, 840);
    let mut gfx = Gfx::new();
    let mut hits = vec![];
    p.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 1300., 840.),
        true,
        &mut |r, id| {
            assert!(r.w > 0. && r.h > 0.);
            hits.push(id.to_owned());
        },
    );
    hits
}

fn click(p: &mut Provider, id: &str) -> Option<(String, Value)> {
    let hits = render(p);
    assert!(hits.iter().any(|s| s == id), "{id} missing: {hits:?}");
    p.action(id)
}

fn open(id: &str, jobs: &[Value]) -> Provider {
    let mut p = Provider::default();
    p.open(id, &json!({"capabilities":["remote"]}), jobs)
        .unwrap();
    p.reply(
        "remote.account.result",
        &json!({"ok":true,"accounts":[{
            "provider":"torbox","hasKey":true,"capabilities":["catalog"],"itemKinds":["webdl"]
        }]}),
    );
    assert_eq!(p.action("provider.next").unwrap().1["kind"], "webdl");
    p
}

fn page(p: &mut Provider, offset: usize, id: &str, more: bool) {
    p.reply("remote.item.result", &json!({"ok":true,"offset":offset,"hasMore":more,
        "items":[{"provider":"torbox","kind":"webdl","itemId":id,"name":id,"stage":"ready",
            "size":4096,"fileCount":3,"files":[
                {"relativePath":"dir/sub/a","fileId":"a","size":1024,"selectable":true},
                {"relativePath":"dir/sub/b","fileId":"b","size":512,"selectable":true},
                {"relativePath":"dir/sub/c","fileId":"c","size":2560,"selectable":true,"infected":true}
            ]}]}));
}

#[test]
fn paging_and_badge_follow_the_linked_package_not_the_selected_row() {
    let job = json!({"provider":"torbox","id":"j","itemId":"two","kind":"webdl",
        "packageId":"pkg","state":"localStarted","updatedAt":"2026-12-10T12:00:00Z"});
    let jobs = [job.clone()];
    let groups = [json!({"id":"pkg","jobIds":["member"]})];
    let mut p = open("torbox", &jobs);
    page(&mut p, 0, "one", true);
    assert!(!render(&mut p).iter().any(|s| s == "provider.tab:0"));
    assert_eq!(click(&mut p, "provider.more").unwrap().1["offset"], 1);
    page(&mut p, 0, "late", false);
    page(&mut p, 1, "two", false);
    assert!(!render(&mut p).iter().any(|s| s == "provider.more"));
    let mut stale = job.clone();
    stale["updatedAt"] = json!("2026-12-10T11:00:00Z");
    stale["state"] = json!("failed");
    p.reply("remote.changed", &json!({"change":"job","job":stale}));
    click(&mut p, "provider.show:j");
    let members = list_targets(&p.take_show_job().unwrap(), &jobs, &groups);
    assert_eq!(members, ["member"]);
    let target = catalog_job(&members, &jobs, &groups).unwrap();
    let mut p = open(&format!("provider:{target}"), &jobs);
    page(&mut p, 0, "one", true);
    assert_eq!(p.action("provider.next").unwrap().1["itemId"], "two");
    page(&mut p, 0, "two", false);
    click(&mut p, "provider.filter:2");
    assert!(render(&mut p).iter().any(|s| s == "provider.show:j"));
    p.reply("remote.changed", &json!({"change":"removed","jobId":"j"}));
    p.reply("remote.changed", &json!({"change":"job","job":job}));
    assert!(
        !render(&mut p)
            .iter()
            .any(|s| s.starts_with("provider.row:"))
    );
    p.action("provider.show:j");
    assert!(p.visible() && p.take_show_job().is_none());
}

#[test]
fn folded_choices_survive_paging_and_added_returns_to_exact_item() {
    let mut p = open("torbox", &[]);
    page(&mut p, 0, "one", true);
    assert!(!render(&mut p).iter().any(|s| s == "provider.tick:4"));
    click(&mut p, "provider.tick:0");
    assert!(!render(&mut p).iter().any(|s| s == "provider.selected"));
    click(&mut p, "provider.tick:3");
    click(&mut p, "provider.fold:1");
    assert!(!render(&mut p).iter().any(|s| s == "provider.tick:3"));
    click(&mut p, "provider.more").unwrap();
    page(&mut p, 1, "two", false);
    let (kind, body) = click(&mut p, "provider.selected").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(body["fileIds"], json!(["b"]));
    assert_eq!(body["itemId"], "one");
    p.reply(
        "remote.addResult",
        &json!({"ok":true,"job":{"provider":"torbox",
        "id":"new","kind":"webdl","itemId":"one","state":"waiting"}}),
    );
    let added = p.take_added().unwrap();
    assert_eq!(added.message, "Added 1 file from one");
    assert_eq!(added.back(), "provider:item:webdl:one");
}
