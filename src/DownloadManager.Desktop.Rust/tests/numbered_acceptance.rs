use inbound_desktop::add::{Add, draw};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::json;

#[test]
fn production_intake_keeps_literal_tags_and_never_queues_a_malformed_neighbor() {
    let mut add = Add::default();
    add.set_links("https://files.test/part[1-]\nhttps://files.test/[final-v2]/[2024-01]/[03-02].zip\nhttps://file[1-3].test/path");
    for n in ["03", "02"] {
        let (kind, body) = add
            .action(if n == "03" { "add.start" } else { "add.next" })
            .unwrap();
        assert_eq!(kind, "job.add");
        assert_eq!(
            body["url"],
            format!("https://files.test/[final-v2]/[2024-01]/{n}.zip")
        );
        add.reply("job.addResult", &json!({"accepted":true}));
    }
    assert!(add.action("add.next").is_none());
    assert!(add.action("add.start").is_none());
}

#[test]
fn rendered_review_preserves_picks_and_skips_bad_bare_and_duplicate_rows() {
    let mut add = Add::default();
    add.set_links("https://files.test/f[007-009].zip\nhttps://files.test/f007.zip\nhttps://bare.test/\nhttps://files.test/f[a,,b].zip");
    let mut bitmap = Bitmap::new(1600, 1000);
    let mut gfx = Gfx::new();
    let mut render = |add: &mut Add| {
        let mut controls = Vec::new();
        draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 1600., 1000.),
            add,
            true,
            &mut |_, id| controls.push(id.to_owned()),
        );
        controls
    };
    for action in ["add.expand.0", "add.row.1", "add.expand", "add.start"] {
        assert!(render(&mut add).iter().any(|id| id == action), "{action}");
        let request = add.action(action);
        if action == "add.start" {
            let (kind, first) = request.unwrap();
            assert_eq!(kind, "job.add");
            assert_eq!(first["url"], "https://files.test/f007.zip");
        }
    }
    add.reply("job.addResult", &json!({"accepted":true}));
    let (kind, last) = add.action("add.next").unwrap();
    assert_eq!(kind, "job.add");
    assert_eq!(last["url"], "https://files.test/f009.zip");
    add.reply("job.addResult", &json!({"accepted":false}));
    assert_eq!(add.action("add.start").unwrap().1["url"], last["url"]);
    add.reply("job.addResult", &json!({"accepted":true}));
    // The unsupported line keeps review open, with no further automatic picks.
    assert!(!add.complete());
    assert!(add.action("add.next").is_none());
    assert!(add.action("add.start").is_none());
    add.action("add.row.5");
    assert!(add.action("add.start").is_none());
    add.action("add.row.4");
    assert_eq!(
        add.action("add.start").unwrap().1["url"],
        "https://bare.test/"
    );
}
