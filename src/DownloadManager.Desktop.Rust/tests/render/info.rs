use super::*;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::Gfx;

#[test]
fn release_dialog_uses_local_notes_and_reflows_as_feature_filters_change() {
    let catalog: Value = serde_json::from_str(CHANGELOG).unwrap();
    for scale in [1_f32, 1.5] {
        let mut bitmap = Bitmap::new((800. * scale) as u32, (1000. * scale) as u32);
        let mut gfx = Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, scale);
        let mut ui = Info::default();
        ui.ready(false, &json!({"capabilities":["torrents"]}), &Value::Null);
        ui.open("whats-new", &Value::Null, &[]);
        assert!(ui.preview_release("0.9.3", catalog.clone()));
        ui.reply("changelog.result", &json!({"versions":[]}));
        let mut draw = |ui: &mut Info| {
            let mut hits = std::collections::HashMap::new();
            let bounds = Rect::new(0., 0., 800., 1000.);
            ui.draw(&mut p, bounds, true, &mut |r, id| {
                hits.insert(id.to_owned(), r);
            });
            let body = hits["info.body"];
            let card = hits["info.elsewhere"];
            let link = hits["info.releases"];
            assert_eq!(body.w, 540.);
            assert_eq!(body.y + body.h / 2., 500.);
            assert_eq!(card.w, 502.);
            assert_eq!(card.h, 32.);
            assert_eq!(link.bottom() + 72., body.bottom());
            (body.h, link.y - card.bottom())
        };
        let (base, gap) = draw(&mut ui);
        assert_eq!(gap, 12.);
        ui.reply("settings.changed", &json!({"torrentsEnabled":true}));
        let torrents = draw(&mut ui).0;
        assert!(torrents > base);
        ui.reply(
            "accounts.snapshot",
            &json!({"accounts":[{"provider":"TorBox","hasKey":true}]}),
        );
        let enabled = draw(&mut ui).0;
        assert!(enabled > torrents);
        ui.action("info.elsewhere");
        let (expanded, gap) = draw(&mut ui);
        assert!(expanded > enabled && gap > 12.);
        ui.close();
        assert!(ui.news.preview.is_none());
    }
}

#[test]
fn extension_status_retry_is_local_only_and_pairing_keeps_store_links() {
    let mut bitmap = Bitmap::new(800, 900);
    let mut gfx = Gfx::new();
    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut ui = Info::default();
    let mut draw = |ui: &mut Info| {
        let mut hits = Vec::new();
        ui.draw(
            &mut p,
            Rect::new(0., 0., 800., 900.),
            false,
            &mut |_, id| hits.push(id.to_owned()),
        );
        hits
    };
    ui.open("browser-ext", &Value::Null, &[]);
    ui.reply("host.statusResult", &json!({}));
    assert!(draw(&mut ui).iter().any(|id| id == "info.refresh"));
    let seen = json!({"chrome":"2026-12-03"});
    ui.reply("host.statusResult", &json!({"extensionsSeen":seen}));
    assert!(!draw(&mut ui).iter().any(|id| id == "info.refresh"));
    ui.set_managed(true);
    assert_eq!(
        ui.open("browser-ext", &json!({"hostKind":"windows"}), &[]),
        None
    );
    ui.reply("host.statusResult", &json!({"extensionsSeen":seen}));
    ui.reply("extensions.seen", &json!({"seen":seen}));
    assert!(ui.status.is_null());
    assert_eq!(ui.action("info.refresh"), None);
    let hits = draw(&mut ui);
    assert!(!hits.iter().any(|id| id == "info.refresh"));
    assert!(
        STORES
            .iter()
            .all(|store| hits.iter().any(|id| id == store.0))
    );
}

#[test]
fn statistics_retries_and_keeps_close_fixed_while_scrolling() {
    for scale in [1_f32, 1.5] {
        let mut bitmap = Bitmap::new((800. * scale) as u32, (900. * scale) as u32);
        let mut gfx = Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, scale);
        let mut ui = Info::default();
        ui.open("statistics", &Value::Null, &[]);
        let mut draw = |ui: &mut Info, w, h| {
            let mut hits = Vec::new();
            ui.draw(&mut p, Rect::new(0., 0., w, h), true, &mut |r, id| {
                hits.push((r, id.to_owned()));
            });
            hits
        };
        ui.reply("error", &Value::Null);
        let hits = draw(&mut ui, 400., 360.);
        let retry = hits.iter().find(|(_, id)| id == "info.refresh").unwrap();
        assert_eq!(ui.action(&retry.1).unwrap().0, "statistics.get");
        ui.reply(
            "statistics.result",
            &json!({"capturedAt":"2026-12-15T15:03:12Z","completedBytes":1536}),
        );
        let hits = draw(&mut ui, 800., 900.);
        assert!(!hits.iter().any(|(_, id)| id == "info.refresh"));
        let body = hits.iter().find(|(_, id)| id == "info.body").unwrap().0;
        assert!((body.h - 732.).abs() < 2., "height at {scale}: {}", body.h);
        let top = draw(&mut ui, 400., 360.);
        ui.scroll(-2000.);
        assert!(ui.offset > 0.);
        let bottom = draw(&mut ui, 400., 360.);
        let (button, close) = bottom.last().unwrap();
        assert_eq!(button.y, top.last().unwrap().0.y);
        assert!(button.y > 280. && button.bottom() <= 360.);
        ui.action(close);
        assert!(!ui.visible());
    }
}
