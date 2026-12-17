use inbound_desktop::shell::{self, Rail, Shell};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect, Rgb};

#[test]
fn wide_footer_plots_both_series_in_the_preview_chart_slot() {
    let bounds = Rect::new(0., 0., 1600., 800.);
    let history = [(100., 28.), (80., 32.), (100., 28.)];
    for scale in [1., 1.5] {
        for dark in [true, false] {
            let mut bitmap = Bitmap::new((bounds.w * scale) as u32, (bounds.h * scale) as u32);
            let state = Shell {
                dark,
                history: &history,
                download: "100 KB/s",
                upload: "28 KB/s",
                enabled: Some(&|_| true),
                ..Default::default()
            };
            let mut speed = Rect::default();
            shell::draw(
                &mut Painter::new(&mut bitmap, &mut Gfx::new(), scale),
                bounds,
                &state,
                &mut |rect, id| {
                    if id == "speed" {
                        speed = rect;
                    }
                },
            );
            assert!(speed.w >= 320. && speed.bottom() <= bounds.bottom());
            let pixel = |x: f32, y: f32| -> Rgb {
                let i = ((y * scale) as usize * bitmap.width as usize + (x * scale) as usize) * 4;
                [bitmap.pixels[i + 2], bitmap.pixels[i + 1], bitmap.pixels[i]]
            };
            let background = pixel(speed.x + 3., speed.cy());
            // Sample the last quarter of the 107 DIP plot, past the old
            // 48 DIP chart width and before the transfer-rate text.
            let x = speed.x + 90.;
            let top = ((speed.cy() - 10.) * scale).ceil() as u32;
            let bottom = ((speed.cy() + 10.) * scale).floor() as u32;
            let colors: Vec<_> = (top..bottom)
                .map(|py| pixel(x, (py as f32 + 0.5) / scale))
                .collect();
            let [blue, orange] = if dark {
                [[0x79, 0xc4, 0xff], [0xf0, 0xa3, 0x5e]]
            } else {
                [[0x09, 0x65, 0xb8], [0xb3, 0x5c, 0x00]]
            };
            for ink in [blue, orange] {
                assert!(
                    colors
                        .iter()
                        .any(|c| c.iter().zip(ink).all(|(a, b)| a.abs_diff(b) < 65)),
                    "missing {ink:?} trace at {scale}x, dark={dark}: {colors:?}"
                );
            }
            assert_ne!(pixel(x, speed.cy() + 3.), background, "missing area tint");
        }
    }
}

#[test]
fn expanded_rail_uses_thirty_dip_rows_and_scrolls_to_its_last_category() {
    for scale in [1., 1.5] {
        let bounds = Rect::new(0., 0., 960., 300.);
        let remotes = [shell::Remote {
            id: "test",
            name: "Team storage",
            kind: "WebDAV",
            ..Default::default()
        }];
        let state = Shell {
            active: "all",
            folded: &["unf", "tor"],
            remotes: &remotes,
            categories: &["Documents", "Archives", "Video"],
            enabled: Some(&|_| true),
            ..Default::default()
        };
        let mut rail = Rail::default();
        let mut bitmap = Bitmap::new((bounds.w * scale) as u32, (bounds.h * scale) as u32);
        let mut gfx = Gfx::new();
        let mut render = |rail: &mut Rail| {
            let mut hits = Vec::new();
            let body = shell::draw_with_rail(
                &mut Painter::new(&mut bitmap, &mut gfx, scale),
                bounds,
                &state,
                rail,
                &mut |rect, id| hits.push((rect, id.to_owned())),
                |_, body, _| body,
            );
            (body, hits)
        };
        let (body, hits) = render(&mut rail);
        let all = hits.iter().find(|(_, id)| id == "nav:all").unwrap().0;
        let unfinished = hits.iter().find(|(_, id)| id == "nav:unf").unwrap().0;
        assert_eq!(all.h, 30.);
        assert_eq!(all.bottom(), unfinished.y);
        assert!(!hits.iter().any(|(_, id)| id == "nav:cat:Video"));
        assert!(rail.wheel((40., all.cy()), -10000.));
        let (_, hits) = render(&mut rail);
        let last = hits.iter().find(|(_, id)| id == "nav:cat:Video").unwrap().0;
        assert_eq!(last.h, 30.);
        assert_eq!(body.bottom() - last.bottom(), 7.);
    }
}
