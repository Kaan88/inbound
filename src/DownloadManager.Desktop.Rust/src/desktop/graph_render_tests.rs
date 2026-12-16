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

fn render_at(graph: &mut Graph, collapsed: bool, now: Instant, reduced_motion: bool) -> Bitmap {
    let mut image = Bitmap::new(846, 200);
    let mut gfx = Gfx::new();
    graph.draw_at(
        &mut Painter::new(&mut image, &mut gfx, 1.),
        Rect::new(0., 0., 846., 200.),
        true,
        collapsed,
        &mut |_, _| {},
        now,
        reduced_motion,
    );
    image
}

// BGRA: orange upload ink has red above green, unlike the gray grid and blue download.
fn orange(image: &Bitmap, region: Rect) -> bool {
    (region.y as usize..region.bottom() as usize).any(|y| {
        let row = y * image.width as usize;
        image.pixels[4 * (row + region.x as usize)..4 * (row + region.right() as usize)]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[2].saturating_sub(pixel[1]) > 30)
    })
}

// BGRA: blue download ink has blue above red, unlike gray grid/text and orange upload.
fn blue(image: &Bitmap, region: Rect) -> bool {
    (region.y as usize..region.bottom() as usize).any(|y| {
        let row = y * image.width as usize;
        image.pixels[4 * (row + region.x as usize)..4 * (row + region.right() as usize)]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[0].saturating_sub(pixel[2]) > 40)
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
    assert!(graph.reply(
        "speed.historyResult",
        &json!({"start":"1970-01-01T00:00:09+00:00", "intervalSeconds":1,
                "bytesPerSecond":[100,0], "uploadBytesPerSecond":null}),
    ));
    check(&mut graph, "↑ Now 1 KB/s");
    assert!(!orange(&render(&mut graph, false), graph.plot));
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
fn idle_tail_stays_blue_after_upload_activity() {
    let mut graph = Graph::default();
    assert!(graph.action("graph:60"));
    graph.sync_upload(
        &[json!({"state":"completed","torrent":{"seeding":true}})],
        0.,
    );
    assert!(graph.reply(
        "speed.historyResult",
        &json!({"start":"2026-12-15T12:00:00+00:00","intervalSeconds":1,
                "bytesPerSecond":[0,0,0,0,0,0],"uploadBytesPerSecond":[512,512,0,0,0,0]}),
    ));
    let image = render(&mut graph, false);
    let plot = graph.plot;
    let tail = Rect::new(plot.right() - 24., plot.bottom() - 3., 20., 4.);
    assert!(orange(&image, plot));
    assert!(blue(&image, tail));
    assert!(!orange(&image, tail));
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

#[test]
fn smooth_scroll_shifts_wave_preserves_gaps_and_settles_without_idle_frames() {
    let mut graph = Graph::default();
    assert!(graph.action("graph:60"));
    let t0 = Instant::now();
    assert!(graph.reply_at(
        "speed.historyResult",
        &json!({
            "start":"2026-12-15T12:00:00Z","intervalSeconds":10,
            "bytesPerSecond":[512,512,-1,512,null,512,512]
        }),
        t0,
        false,
    ));
    assert!(graph.next_frame_at(t0, false).is_none());
    let before = render_at(&mut graph, false, t0, false);
    let plot = graph.plot;
    let dx = plot.w / 6.;
    let y = plot.cy();
    assert!(blue(
        &before,
        Rect::new(plot.x + 3. * dx - 3., y - 3., 6., 6.)
    ));
    assert!(!blue(
        &before,
        Rect::new(plot.x + 2. * dx - 10., plot.y, 20., plot.h)
    ));

    // Advance by one interval with a gap entering on the right.
    let t1 = t0 + Duration::from_secs(1);
    assert!(graph.reply_at(
        "speed.historyResult",
        &json!({
            "start":"2026-12-15T12:00:10Z","intervalSeconds":10,
            "bytesPerSecond":[512,-1,512,null,512,512,null]
        }),
        t1,
        false,
    ));
    // At arrival (offset = 1.0), every surviving sample remains at its pre-arrival x.
    let arrival = render_at(&mut graph, false, t1, false);
    assert!(blue(
        &arrival,
        Rect::new(plot.x + 3. * dx - 3., y - 3., 6., 6.)
    ));
    assert!(blue(
        &arrival,
        Rect::new(plot.x + 0.5 * dx - 2., y - 2., 4., 4.)
    ));
    assert!(blue(
        &arrival,
        Rect::new(plot.x + 5.5 * dx - 2., y - 2., 4., 4.)
    ));
    assert!(!blue(
        &arrival,
        Rect::new(plot.x + 2. * dx - 10., plot.y, 20., plot.h)
    ));

    // Halfway through (offset = 0.5), samples glide left by 0.5 slot without bridging gaps.
    let t_mid = t1 + Duration::from_millis(500);
    assert_eq!(
        graph.next_frame_at(t_mid, false),
        Some(t_mid + Duration::from_millis(12))
    );
    let mid = render_at(&mut graph, false, t_mid, false);
    assert!(blue(
        &mid,
        Rect::new(plot.x + 0.25 * dx - 2., y - 2., 4., 4.)
    ));
    assert!(blue(
        &mid,
        Rect::new(plot.x + 2.5 * dx - 3., y - 3., 6., 6.)
    ));
    assert!(blue(&mid, Rect::new(plot.x + 5. * dx - 2., y - 2., 4., 4.)));
    for blank in [1.5, 3., 3.5, 5.8] {
        let x = plot.x + blank * dx;
        assert!(
            !blue(&mid, Rect::new(x - 8., plot.y, 16., plot.h)),
            "unexpected ink at slot {blank}"
        );
    }

    // Hovering a scrolled gap draws no rate dot; hovering a scrolled sample selects that sample.
    let gap_x = plot.x + 3.5 * dx;
    assert!(graph.pointer(gap_x, y));
    let hovered_gap = render_at(&mut graph, false, t_mid, false);
    assert!(!blue(
        &hovered_gap,
        Rect::new(gap_x - 5., plot.y + 24., 10., plot.h - 24.)
    ));
    let dot_x = plot.x + 2.5 * dx;
    assert_eq!(hover_age(plot, 6, 0.5, dot_x), 4);
    assert!(graph.tooltip(4, (512., f64::NAN)).starts_with("512 B/s · "));
    assert!(graph.tooltip(4, (512., f64::NAN)).ends_with(" · 40 s ago"));
    graph.pointer = None;

    // Final settling frame paints at offset = 0 and clears frame scheduling (no idle redraws).
    let t_end = t1 + Duration::from_secs(1);
    // The Inspector's damage bleed touches the first two DIP of the header.
    // It must not consume the final frame without painting the wave.
    let area = Rect::new(0., 0., 846., 200.);
    let mut image = Bitmap::new(846, 200);
    let mut gfx = Gfx::new();
    let mut p = Painter::new(&mut image, &mut gfx, 1.);
    p.clip(Rect::new(
        0.,
        0.,
        area.w,
        area.h - Graph::panel_height(area, false) + 2.,
    ));
    graph.draw_at(&mut p, area, true, false, &mut |_, _| {}, t_end, false);
    assert!(graph.skipped_plot);
    assert_eq!(graph.next_frame_at(t_end, false), Some(t_end));
    // A separate footer repaint in the same update must not consume
    // the outstanding final frame either.
    let mut p = Painter::new(&mut image, &mut gfx, 1.);
    p.clip(Rect::new(0., area.bottom() - 2., area.w, 2.));
    graph.draw_at(&mut p, area, true, false, &mut |_, _| {}, t_end, false);
    assert!(graph.skipped_plot);
    assert_eq!(graph.next_frame_at(t_end, false), Some(t_end));
    let settled = render_at(&mut graph, false, t_end, false);
    assert!(graph.next_frame_at(t_end, false).is_none());
    assert!(blue(
        &settled,
        Rect::new(plot.x + 2. * dx - 3., y - 3., 6., 6.)
    ));
    assert!(!blue(
        &settled,
        Rect::new(plot.x + 2.5 * dx - 8., plot.y, 16., plot.h)
    ));
    assert!(!blue(
        &settled,
        Rect::new(plot.x + 5.8 * dx - 8., plot.y, 16., plot.h)
    ));
}

#[test]
fn reduced_motion_and_collapsed_or_cancelled_scroll_schedule_no_frames() {
    let mut graph = Graph::default();
    assert!(graph.action("graph:60"));
    let t0 = Instant::now();
    assert!(graph.reply_at(
        "speed.historyResult",
        &json!({
            "start":"2026-12-15T12:00:00Z","intervalSeconds":10,
            "bytesPerSecond":[512,512,-1,512,null,512,512]
        }),
        t0,
        true,
    ));
    let t1 = t0 + Duration::from_secs(1);
    assert!(graph.reply_at(
        "speed.historyResult",
        &json!({
            "start":"2026-12-15T12:00:10Z","intervalSeconds":10,
            "bytesPerSecond":[512,-1,512,null,512,512,null]
        }),
        t1,
        true,
    ));
    assert!(graph.next_frame_at(t1, true).is_none());
    let reduced = render_at(&mut graph, false, t1, true);
    let plot = graph.plot;
    let dx = plot.w / 6.;
    let y = plot.cy();
    // With reduced motion, the isolated dot jumps immediately to its settled slot (2.0).
    assert!(blue(
        &reduced,
        Rect::new(plot.x + 2. * dx - 3., y - 3., 6., 6.)
    ));
    assert!(!blue(
        &reduced,
        Rect::new(plot.x + 3. * dx - 8., plot.y, 16., plot.h)
    ));

    // Collapsing cancels an active scroll; cancel_scroll() does the same on minimize/hide.
    let t2 = t1 + Duration::from_secs(1);
    assert!(graph.reply_at(
        "speed.historyResult",
        &json!({
            "start":"2026-12-15T12:00:20Z","intervalSeconds":10,
            "bytesPerSecond":[-1,512,null,512,512,null,null]
        }),
        t2,
        false,
    ));
    assert!(graph.next_frame_at(t2, false).is_some());
    let _ = render_at(&mut graph, true, t2 + Duration::from_millis(100), false);
    assert!(
        graph
            .next_frame_at(t2 + Duration::from_millis(100), false)
            .is_none()
    );

    let t3 = t2 + Duration::from_secs(1);
    assert!(graph.reply_at(
        "speed.historyResult",
        &json!({
            "start":"2026-12-15T12:00:30Z","intervalSeconds":10,
            "bytesPerSecond":[512,null,512,512,null,null,null]
        }),
        t3,
        false,
    ));
    assert!(graph.next_frame_at(t3, false).is_some());
    graph.cancel_scroll();
    assert!(graph.next_frame_at(t3, false).is_none());
}
