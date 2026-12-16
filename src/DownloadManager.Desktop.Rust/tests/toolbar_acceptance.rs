use inbound_desktop::shell::{self, Shell, Tone};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};

fn render(bounds: Rect, scale: f32, state: &Shell<'_>) -> (Bitmap, Rect, Vec<(Rect, String)>) {
    let mut bitmap = Bitmap::new(
        (bounds.w * scale).round() as u32,
        (bounds.h * scale).round() as u32,
    );
    let mut hits = Vec::new();
    let body = shell::draw(
        &mut Painter::new(&mut bitmap, &mut Gfx::new(), scale),
        bounds,
        state,
        &mut |r, id| hits.push((r, id.to_owned())),
    );
    (bitmap, body, hits)
}

fn hit_rect(hits: &[(Rect, String)], id: &str) -> Rect {
    hits.iter()
        .find(|(r, k)| k == id && r.y < 46.)
        .unwrap_or_else(|| panic!("missing toolbar hit {id}"))
        .0
}

fn count_color(bitmap: &Bitmap, rect: Rect, scale: f32, target: [u8; 3], tol: u8) -> usize {
    let x0 = (rect.x * scale).floor().max(0.) as usize;
    let y0 = (rect.y * scale).floor().max(0.) as usize;
    let x1 = ((rect.right() * scale).ceil() as usize).min(bitmap.width as usize);
    let y1 = ((rect.bottom() * scale).ceil() as usize).min(bitmap.height as usize);
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * bitmap.width as usize + x) * 4;
            let px = [bitmap.pixels[i + 2], bitmap.pixels[i + 1], bitmap.pixels[i]];
            if px.iter().zip(target).all(|(a, b)| a.abs_diff(b) <= tol) {
                count += 1;
            }
        }
    }
    count
}

fn pixel_at(bitmap: &Bitmap, x: f32, y: f32, scale: f32) -> [u8; 3] {
    let px = ((x * scale).floor() as usize).min(bitmap.width as usize - 1);
    let py = ((y * scale).floor() as usize).min(bitmap.height as usize - 1);
    let i = (py * bitmap.width as usize + px) * 4;
    [bitmap.pixels[i + 2], bitmap.pixels[i + 1], bitmap.pixels[i]]
}

fn count_contrast(bitmap: &Bitmap, rect: Rect, scale: f32, bg: [u8; 3], min_diff: u8) -> usize {
    let x0 = (rect.x * scale).floor().max(0.) as usize;
    let y0 = (rect.y * scale).floor().max(0.) as usize;
    let x1 = ((rect.right() * scale).ceil() as usize).min(bitmap.width as usize);
    let y1 = ((rect.bottom() * scale).ceil() as usize).min(bitmap.height as usize);
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * bitmap.width as usize + x) * 4;
            let px = [bitmap.pixels[i + 2], bitmap.pixels[i + 1], bitmap.pixels[i]];
            if px.iter().zip(bg).any(|(a, b)| a.abs_diff(b) >= min_diff) {
                count += 1;
            }
        }
    }
    count
}

fn region_bytes(bitmap: &Bitmap, rect: Rect, scale: f32) -> Vec<u8> {
    let x0 = (rect.x * scale).floor().max(0.) as usize;
    let y0 = (rect.y * scale).floor().max(0.) as usize;
    let x1 = ((rect.right() * scale).ceil() as usize).min(bitmap.width as usize);
    let y1 = ((rect.bottom() * scale).ceil() as usize).min(bitmap.height as usize);
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        let row = y * bitmap.width as usize * 4;
        out.extend_from_slice(&bitmap.pixels[row + x0 * 4..row + x1 * 4]);
    }
    out
}

fn sample_shell<'a>(dark: bool) -> Shell<'a> {
    Shell {
        dark,
        active: "all",
        server: "This PC",
        limit: "Unlimited",
        queue: Some(("Main", "queueStop:0-g0:Main", true)),
        tone: Tone::Ok,
        connection: "Connected",
        enabled: Some(&|_| true),
        ..Default::default()
    }
}

#[test]
fn toolbar_buttons_share_equal_heights_and_preserve_shell_geometry() {
    for scale in [1.0_f32, 1.5] {
        for width in [1600., 1280., 900., 720., 600., 480.] {
            let bounds = Rect::new(0., 0., width, 800.);
            let state = sample_shell(true);
            let (_, body, hits) = render(bounds, scale, &state);
            assert_eq!(
                body.y, 46.,
                "body top shifted at width={width} scale={scale}"
            );
            assert_eq!(
                body.h,
                bounds.h - 74.,
                "body height shifted at width={width} scale={scale}"
            );
            let toolbar_hits: Vec<_> = hits
                .iter()
                .filter(|(r, id)| r.y < 46. && id != "palette")
                .collect();
            assert!(!toolbar_hits.is_empty());
            let expected_y = toolbar_hits[0].0.y;
            let expected_h = toolbar_hits[0].0.h;
            assert_eq!(
                expected_h, 30.,
                "toolbar height at width={width} scale={scale}"
            );
            for (r, id) in &toolbar_hits {
                assert_eq!(
                    r.y, expected_y,
                    "{id} y mismatch at width={width} scale={scale}: {r:?}"
                );
                assert_eq!(
                    r.h, expected_h,
                    "{id} height mismatch at width={width} scale={scale}: {r:?}"
                );
                assert!(
                    r.x >= 0. && r.right() <= width && r.y >= 0. && r.bottom() <= 46.,
                    "{id} out of toolbar bounds at width={width} scale={scale}: {r:?}"
                );
            }
            // No overlapping toolbar hit rects (excluding the nested Ctrl+K chip inside search).
            for (i, (a, id_a)) in toolbar_hits.iter().enumerate() {
                for (b, id_b) in &toolbar_hits[i + 1..] {
                    let overlap_x = a.x < b.right() - 0.01 && b.x < a.right() - 0.01;
                    let overlap_y = a.y < b.bottom() - 0.01 && b.y < a.bottom() - 0.01;
                    assert!(
                        !(overlap_x && overlap_y),
                        "toolbar overlap between {id_a} ({a:?}) and {id_b} ({b:?}) at width={width} scale={scale}"
                    );
                }
            }
            // Owner override: no Add split button.
            assert_eq!(
                hits.iter()
                    .filter(|(r, id)| r.y < 46. && id.starts_with("add"))
                    .count(),
                1,
                "expected single Add button without split at width={width} scale={scale}"
            );
        }
    }
}

#[test]
fn inspector_keeps_fixed_width_and_shows_active_treatment() {
    for dark in [true, false] {
        let selected = if dark {
            [0x2b, 0x3d, 0x51]
        } else {
            [0xdf, 0xed, 0xfc]
        };
        let accent = if dark {
            [0x79, 0xc4, 0xff]
        } else {
            [0x09, 0x65, 0xb8]
        };
        for scale in [1.0_f32, 1.5] {
            for width in [1440., 1280., 900., 720.] {
                let bounds = Rect::new(0., 0., width, 800.);
                let mut closed_state = sample_shell(dark);
                closed_state.inspector_open = false;
                let mut open_state = sample_shell(dark);
                open_state.inspector_open = true;

                let (bmp_closed, _, hits_closed) = render(bounds, scale, &closed_state);
                let (bmp_open, _, hits_open) = render(bounds, scale, &open_state);

                let tb_closed: Vec<_> = hits_closed
                    .iter()
                    .filter(|(r, _)| r.y < 46.)
                    .cloned()
                    .collect();
                let tb_open: Vec<_> = hits_open
                    .iter()
                    .filter(|(r, _)| r.y < 46.)
                    .cloned()
                    .collect();
                assert_eq!(
                    tb_closed, tb_open,
                    "toggling Inspector shifted toolbar geometry (dark={dark} width={width} scale={scale})"
                );

                let insp = hit_rect(&hits_open, "inspector");
                if width >= 1280. {
                    assert!(
                        insp.w >= 94.,
                        "wide Inspector button should keep fixed >=94 DIP width: {insp:?}"
                    );
                }
                assert_ne!(
                    region_bytes(&bmp_closed, insp, scale),
                    region_bytes(&bmp_open, insp, scale),
                    "active Inspector must paint distinct treatment"
                );
                assert!(
                    count_color(&bmp_open, insp, scale, selected, 8)
                        >= (120. * scale * scale) as usize,
                    "active Inspector missing selected fill (dark={dark} width={width} scale={scale})"
                );
                assert!(
                    count_color(&bmp_open, insp, scale, accent, 42)
                        >= (12. * scale * scale) as usize,
                    "active Inspector missing accent icon/text ink (dark={dark} width={width} scale={scale})"
                );
                let win_bg = if dark {
                    [0x20, 0x20, 0x20]
                } else {
                    [0xf7, 0xf8, 0xfa]
                };
                assert_eq!(
                    pixel_at(&bmp_closed, insp.x + 4., insp.y + 4., scale),
                    win_bg,
                    "inactive Inspector fill should match toolbar background"
                );
                assert_eq!(
                    pixel_at(&bmp_open, insp.x + 4., insp.y + 4., scale),
                    selected,
                    "active Inspector fill should match selected color"
                );
            }
        }
    }
}

#[test]
fn limit_button_renders_speed_icon_and_meeting_accent_clock() {
    for scale in [1.0_f32, 1.5] {
        for width in [1440., 900., 720.] {
            let bounds = Rect::new(0., 0., width, 800.);
            let normal = sample_shell(true);
            let mut meeting = sample_shell(true);
            meeting.limit = "Meeting · 2 MB/s";

            let (bmp_normal, _, hits_normal) = render(bounds, scale, &normal);
            let (bmp_meeting, _, hits_meeting) = render(bounds, scale, &meeting);

            let r_normal = hit_rect(&hits_normal, "limit");
            let r_meeting = hit_rect(&hits_meeting, "limit");
            let icon_box = if r_normal.w <= 40. {
                r_normal
            } else {
                Rect::new(r_normal.x + 8., r_normal.y + 4., 18., r_normal.h - 8.)
            };
            let text_ink = [0xe6, 0xe6, 0xe6];
            let accent = [0x79, 0xc4, 0xff];
            assert!(
                count_color(&bmp_normal, icon_box, scale, text_ink, 64)
                    >= (12. * scale * scale) as usize,
                "Limit button missing speed icon at width={width} scale={scale} ({r_normal:?})"
            );
            let meeting_icon_box = if r_meeting.w <= 40. {
                r_meeting
            } else {
                Rect::new(r_meeting.x + 8., r_meeting.y + 4., 18., r_meeting.h - 8.)
            };
            assert!(
                count_color(&bmp_meeting, meeting_icon_box, scale, accent, 48)
                    >= (10. * scale * scale) as usize,
                "Meeting limit missing accent clock icon at width={width} scale={scale} ({r_meeting:?})"
            );
        }
    }
}

#[test]
fn queue_split_joins_halves_with_semantic_icons_and_independent_hover() {
    for scale in [1.0_f32, 1.5] {
        for width in [1440., 720.] {
            let bounds = Rect::new(0., 0., width, 800.);
            let running = sample_shell(true);
            let mut stopped = sample_shell(true);
            stopped.queue = Some(("Main", "queueStart:0-g0:Main", false));
            let mut hover_menu = sample_shell(true);
            hover_menu.hovered = "queueMenu";

            let (bmp_run, _, hits_run) = render(bounds, scale, &running);
            let (bmp_stop, _, hits_stop) = render(bounds, scale, &stopped);
            let (bmp_hover, _, _) = render(bounds, scale, &hover_menu);

            let left = hit_rect(&hits_run, "queueStop:0-g0:Main");
            let right = hit_rect(&hits_run, "queueMenu");
            assert_eq!(
                left.right(),
                right.x,
                "queue split halves must join cleanly"
            );
            assert_eq!(left.y, right.y);
            assert_eq!(left.h, right.h);
            assert_eq!(right.w, 29.);

            // Running Stop icon is accent blue; stopped Play icon is green.
            let icon_slot = Rect::new(left.x + 8., left.y + 4., 18., left.h - 8.);
            let blue = [0x79, 0xc4, 0xff];
            let green = [0x5d, 0xc8, 0x79];
            assert!(
                count_color(&bmp_run, icon_slot, scale, blue, 48) >= (10. * scale * scale) as usize,
                "running queue split missing blue Stop icon at width={width} scale={scale}"
            );
            let stop_left = hit_rect(&hits_stop, "queueStart:0-g0:Main");
            let stop_icon_slot =
                Rect::new(stop_left.x + 8., stop_left.y + 4., 18., stop_left.h - 8.);
            assert!(
                count_color(&bmp_stop, stop_icon_slot, scale, green, 48)
                    >= (10. * scale * scale) as usize,
                "stopped queue split missing green Play icon at width={width} scale={scale}"
            );

            // Inner seam must not expose the window background (no pinched inner corner radius).
            let seam_strip = Rect::new(left.right() - 2., left.y + 2., 4., left.h - 4.);
            let win_bg = [0x20, 0x20, 0x20];
            assert_eq!(
                count_color(&bmp_run, seam_strip, scale, win_bg, 4),
                0,
                "queue split inner seam pinched to window background at width={width} scale={scale}"
            );

            // Hovering queueMenu changes only the right half, leaving the left half unchanged.
            let left_inner = Rect::new(left.x + 2., left.y + 2., left.w - 4., left.h - 4.);
            let right_inner = Rect::new(right.x + 2., right.y + 2., right.w - 4., right.h - 4.);
            assert_eq!(
                region_bytes(&bmp_run, left_inner, scale),
                region_bytes(&bmp_hover, left_inner, scale),
                "hovering queueMenu must not repaint left split half"
            );
            assert_ne!(
                region_bytes(&bmp_run, right_inner, scale),
                region_bytes(&bmp_hover, right_inner, scale),
                "hovering queueMenu must highlight right split half"
            );
        }
    }
}

#[test]
fn my_torbox_uses_accent_ink_even_when_inactive_and_selected_fill_when_active() {
    for dark in [true, false] {
        let accent = if dark {
            [0x79, 0xc4, 0xff]
        } else {
            [0x09, 0x65, 0xb8]
        };
        let selected = if dark {
            [0x2b, 0x3d, 0x51]
        } else {
            [0xdf, 0xed, 0xfc]
        };
        for scale in [1.0_f32, 1.5] {
            for width in [1440., 720.] {
                let bounds = Rect::new(0., 0., width, 800.);
                let inactive = sample_shell(dark);
                let mut active = sample_shell(dark);
                active.active = "torbox";

                let (bmp_inactive, _, hits_in) = render(bounds, scale, &inactive);
                let (bmp_active, _, hits_act) = render(bounds, scale, &active);

                let r = hit_rect(&hits_in, "torbox");
                assert_eq!(r, hit_rect(&hits_act, "torbox"));
                assert!(
                    count_color(&bmp_inactive, r, scale, accent, 48)
                        >= (12. * scale * scale) as usize,
                    "inactive My TorBox must use accent ink (dark={dark} width={width} scale={scale})"
                );
                let card_bg = if dark {
                    [0x29, 0x29, 0x29]
                } else {
                    [0xff, 0xff, 0xff]
                };
                assert_eq!(
                    pixel_at(&bmp_inactive, r.x + 4., r.y + 4., scale),
                    card_bg,
                    "inactive My TorBox fill should stay card background"
                );
                assert_eq!(
                    pixel_at(&bmp_active, r.x + 4., r.y + 4., scale),
                    selected,
                    "active My TorBox fill should match selected color"
                );
                assert!(
                    count_color(&bmp_active, r, scale, selected, 8)
                        >= (120. * scale * scale) as usize,
                    "active My TorBox missing selected fill (dark={dark} width={width} scale={scale})"
                );
            }
        }
    }
}

#[test]
fn server_host_selector_shows_connected_status_dot_wide_and_compact() {
    for dark in [true, false] {
        let ok = if dark {
            [0x5d, 0xc8, 0x79]
        } else {
            [0x1b, 0x71, 0x30]
        };
        let warn = if dark {
            [0xe0, 0xa9, 0x3e]
        } else {
            [0x8a, 0x5a, 0x00]
        };
        let err = if dark {
            [0xf5, 0x8b, 0x8b]
        } else {
            [0xb3, 0x26, 0x1e]
        };
        for scale in [1.0_f32, 1.5] {
            for width in [1440., 720.] {
                let bounds = Rect::new(0., 0., width, 800.);
                for (tone, ink) in [(Tone::Ok, ok), (Tone::Warning, warn), (Tone::Error, err)] {
                    let mut state = sample_shell(dark);
                    state.tone = tone;
                    let (bitmap, _, hits) = render(bounds, scale, &state);
                    let r = hit_rect(&hits, "server");
                    let dot_region = if r.w <= 40. {
                        Rect::new(r.x + 20., r.y + 8., 12., 14.)
                    } else {
                        Rect::new(r.right() - 32., r.y + 8., 12., 14.)
                    };
                    assert!(
                        count_color(&bitmap, dot_region, scale, ink, 28)
                            >= (12. * scale * scale) as usize,
                        "server button missing status dot for dark={dark} width={width} scale={scale} rect={r:?}"
                    );
                    if width >= 1440. {
                        // Owner override: connected host selector keeps its dropdown chevron.
                        let chevron = Rect::new(r.right() - 20., r.y + 8., 14., 14.);
                        let card_bg = if dark {
                            [0x29, 0x29, 0x29]
                        } else {
                            [0xff, 0xff, 0xff]
                        };
                        assert!(
                            count_contrast(&bitmap, chevron, scale, card_bg, 40)
                                >= (6. * scale * scale) as usize,
                            "wide host selector missing dropdown chevron (dark={dark} scale={scale})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn footer_keeps_totals_on_left_and_rates_before_connection_and_update() {
    for scale in [1., 1.5] {
        for w in [720., 1280., 1600.] {
            let shell = Shell {
                download: "1.2 MB/s",
                upload: "32 KB/s",
                connection: "Connected",
                update: "0.9.3",
                selected: 3,
                enabled: Some(&|_| true),
                ..Default::default()
            };
            let (bmp, _, hits) = render(Rect::new(0., 0., w, 720.), scale, &shell);
            let rate = hits.iter().find(|(_, id)| id == "speed").unwrap().0;
            let with_space = Shell {
                free_space: "D: 12.3 GB free",
                ..shell
            };
            let (_, _, space_hits) = render(Rect::new(0., 0., w, 720.), scale, &with_space);
            let measured = space_hits.iter().find(|(_, id)| id == "speed").unwrap().0;
            if w >= 1280. {
                assert!(measured.right() + 75. < rate.right());
            } else {
                assert_eq!(measured.x, rate.x);
            }
            let update = hits.iter().find(|(_, id)| id == "update").unwrap().0;
            assert!(
                rate.x > w * 0.4 && rate.right() < update.x - 50.,
                "{rate:?}"
            );
            let totals = Rect::new(8., 695., 100., 20.);
            assert!(count_contrast(&bmp, totals, scale, pixel_at(&bmp, 5., 705., scale), 30) > 12);
        }
    }
}
