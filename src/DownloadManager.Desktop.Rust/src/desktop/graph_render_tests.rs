use super::*;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::Gfx;

fn render(graph: &mut Graph, collapsed: bool) -> Bitmap {
    let mut image = Bitmap::new(846, 200);
    let mut gfx = Gfx::new();
    graph.draw(
        &mut Painter::new(&mut image, &mut gfx, 1.),
        Rect::new(0., 0., 846., 200.),
        true,
        collapsed,
        &mut |_, _| {},
    );
    image
}

// BGRA: orange upload ink has red above green, unlike the gray grid and blue download.
fn orange(image: &Bitmap, region: Rect) -> bool {
    (region.y as usize..region.bottom() as usize).any(|y| {
        let row = y * image.width as usize;
        image.pixels[4 * (row + region.x as usize)..4 * (row + region.right() as usize)]
            .chunks_exact(4)
            .any(|pixel| pixel[2].saturating_sub(pixel[1]) > 30)
    })
}

#[test]
fn collapsed_upload_shows_live_total_until_a_sample_including_zero_arrives() {
    let mut graph = Graph::default();
    let jobs = [
        json!({"state":"downloading","updatedAt":"1970-01-01T00:00:00Z","torrent":{"uploadRate":256}}),
        json!({"state":"completed","torrent":{"seeding":true,"uploadRate":768}}),
    ];
    let check = |graph: &mut Graph, expected: &str| {
        let image = render(graph, true);
        let mut reference = Bitmap::new(846, 200);
        let mut gfx = Gfx::new();
        let mut p = Painter::new(&mut reference, &mut gfx, 1.);
        let cell = Rect::new(482., 173., 150., 22.);
        p.fill(cell, [32; 3]);
        p.text_center(Ui, 11., cell, expected, [240, 163, 94]);
        assert!(orange(&image, cell));
        for y in 173..195 {
            let start = (y * 846 + 482) * 4;
            let row = start..start + 150 * 4;
            assert_eq!(
                &image.pixels[row.clone()],
                &reference.pixels[row],
                "{expected}"
            );
        }
    };
    graph.sync_upload(&jobs, 10.);
    check(&mut graph, "↑ Now 1 KB/s");
    graph.sync_upload(&jobs, 11.);
    check(&mut graph, "↑ Now 768 B/s");
    for rate in [512, 0] {
        graph.reply(
            "speed.historyResult",
            &json!({"bytesPerSecond":[100],"uploadBytesPerSecond":[rate]}),
        );
        check(&mut graph, &format!("↑ Now {rate} B/s"));
    }
}

#[test]
fn active_and_seeding_lines_show_measured_rates_and_break_at_gaps() {
    let mut graph = Graph::default();
    assert!(graph.action("graph:60"));
    for (job, rate) in [
        (json!({"state":"verifying","torrent":{}}), 512),
        (json!({"state":"completed","torrent":{"seeding":true}}), 0),
    ] {
        graph.sync_upload(&[job], 0.);
        assert!(graph.reply(
            "speed.historyResult",
            &json!({"intervalSeconds":10,"bytesPerSecond":[768,768,768,768,768,768,768],
                    "uploadBytesPerSecond":[rate,rate,-1,rate,null,rate,rate]}),
        ));
        let image = render(&mut graph, false);
        let plot = graph.plot;
        let y = if rate == 0 {
            plot.bottom() - 1.
        } else {
            plot.cy()
        };
        for slot in [0.5, 3., 5.5] {
            let x = plot.x + plot.w * slot / 6.;
            assert!(orange(&image, Rect::new(x - 2., y - 2., 4., 4.)));
        }
        for slot in [2., 4.] {
            let x = plot.x + plot.w * slot / 6.;
            assert!(!orange(&image, Rect::new(x - 10., plot.y, 20., plot.h)));
        }
        graph.sync_upload(&[json!({"state":"paused","torrent":{"seeding":true}})], 0.);
        let paused = render(&mut graph, false);
        assert!(!orange(&paused, plot));
        graph.sync_upload(&[], 0.);
        assert!(graph.reply(
            "speed.historyResult",
            &json!({"intervalSeconds":10,"bytesPerSecond":[768,768,768,768,768,768,768]}),
        ));
        assert!(paused.pixels == render(&mut graph, false).pixels);
    }
}
