use super::*;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::Gfx;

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
