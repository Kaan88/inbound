use inbound_desktop::{list::List, overlay::Overlay};
use mdshared_text::Bitmap;
use mdshared_ui::{
    gfx::{Gfx, Painter, Rect},
    host::{Event, KeyPress},
    keys::{KeyName, KeyName::*, Mods},
};
use serde_json::json;
use std::collections::HashMap;

fn press(overlay: &mut Overlay, name: KeyName, mods: Mods) -> Option<String> {
    overlay.event(&Event::Key(KeyPress {
        name: Some(name),
        text: None,
        mods,
        repeat: false,
    }))
}

fn key(overlay: &mut Overlay, name: KeyName) -> Option<String> {
    press(overlay, name, Mods::default())
}

fn render_with(
    overlay: &mut Overlay,
    w: f32,
    h: f32,
    dark: bool,
    enabled: &dyn Fn(&str) -> bool,
) -> (HashMap<String, Rect>, Rect, Bitmap) {
    let mut bitmap = Bitmap::new(w.ceil() as u32, h.ceil() as u32);
    let mut gfx = Gfx::new();
    let mut hits = HashMap::new();
    let mut backdrops = Vec::new();
    overlay.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., w, h),
        &List::default(),
        &[],
        dark,
        enabled,
        &mut |rect, id| {
            if id == "overlay:backdrop" {
                backdrops.push(rect);
            } else {
                hits.insert(id.to_owned(), rect);
            }
        },
    );
    // Recover card bounds from the 4 outside() backdrop rectangles around it.
    let card_top = backdrops
        .iter()
        .find(|r| r.x == 0. && r.y == 0. && (r.w - w).abs() < 0.5)
        .map_or(0., |r| r.bottom());
    let card_bottom = backdrops
        .iter()
        .find(|r| r.x == 0. && (r.w - w).abs() < 0.5 && r.y > 0.)
        .map_or(h, |r| r.y);
    let card_left = backdrops
        .iter()
        .find(|r| r.x == 0. && (r.y - card_top).abs() < 0.5)
        .map_or(0., |r| r.right());
    let card_right = backdrops
        .iter()
        .find(|r| r.x > card_left && (r.y - card_top).abs() < 0.5)
        .map_or(w, |r| r.x);
    let card = Rect::new(
        card_left,
        card_top,
        (card_right - card_left).max(0.),
        (card_bottom - card_top).max(0.),
    );
    (hits, card, bitmap)
}

fn render(overlay: &mut Overlay, w: f32, h: f32) -> (HashMap<String, Rect>, Rect, Bitmap) {
    render_with(overlay, w, h, true, &|_| true)
}

fn region_bytes(bitmap: &Bitmap, r: Rect) -> Vec<u8> {
    let x0 = (r.x.max(0.) as u32).min(bitmap.width);
    let y0 = (r.y.max(0.) as u32).min(bitmap.height);
    let x1 = (r.right().ceil().max(0.) as u32).min(bitmap.width);
    let y1 = (r.bottom().ceil().max(0.) as u32).min(bitmap.height);
    let mut out = Vec::new();
    for y in y0..y1 {
        let row_start = ((y * bitmap.width + x0) * 4) as usize;
        let row_end = ((y * bitmap.width + x1) * 4) as usize;
        out.extend_from_slice(&bitmap.pixels[row_start..row_end]);
    }
    out
}

fn has_variation(bytes: &[u8]) -> bool {
    let (chunks, _) = bytes.as_chunks::<4>();
    chunks
        .first()
        .is_some_and(|first| chunks[1..].iter().any(|px| px != first))
}

#[test]
fn preserves_every_existing_action_and_adds_grouped_preview_items_without_stubs() {
    let mut menu = Overlay::default();
    menu.open("menu");
    let (_, _, _) = render(&mut menu, 1280., 1100.);

    // Walk every row with Down until wrapping back to "add".
    key(&mut menu, Down);
    assert_eq!(menu.focused(), "add");
    let mut seen = vec![menu.focused().to_owned()];
    loop {
        key(&mut menu, Down);
        let current = menu.focused().to_owned();
        if current == "add" {
            break;
        }
        seen.push(current);
        assert!(seen.len() < 100, "menu navigation did not wrap cleanly");
    }

    // All 26 original actions must be preserved.
    let preserved = [
        "add",
        "container-import",
        "palette",
        "torbox",
        "torbox-hosters",
        "scheduler",
        "queues",
        "statistics",
        "columns",
        "options",
        "whats-new",
        "update",
        "browser-ext",
        #[cfg(windows)]
        "browser.repair",
        "browser.diagnostics",
        "about",
        "stop-all",
        "delete-completed",
        "theme",
        "export-list",
        "import-list",
        "clean-orphans",
        "archive.file",
        "archive.passwordSelected",
        "archive.selected",
        "exit",
    ];
    for id in preserved {
        assert!(
            seen.iter().any(|s| s == id),
            "missing preserved menu action: {id}"
        );
    }

    // Approved usability-preview additions (Remote files, Needs attention, View toggles).
    for id in [
        "nav:attention",
        "nav:sites-home",
        "sites-add",
        "nav:sites-transfers",
        "inspector",
        "speed",
    ] {
        assert!(
            seen.iter().any(|s| s == id),
            "missing approved usability-preview action: {id}"
        );
    }

    // Demo-only preview stubs must not appear.
    for stub in ["tips", "reset"] {
        assert!(!seen.iter().any(|s| s == stub), "unexpected stub: {stub}");
    }
    assert_eq!(seen.last().map(String::as_str), Some("exit"));
}

#[test]
fn wide_layout_renders_two_grouped_columns_with_icons_sections_and_theme_toggle() {
    let mut menu = Overlay::default();
    menu.open("menu");
    let (hits, card, dark_bmp) = render_with(&mut menu, 1280., 1100., true, &|_| true);

    assert!(
        (card.w - 578.).abs() < 1.,
        "expected 578px wide card, got {}",
        card.w
    );

    let left_ids = [
        "add",
        "container-import",
        "palette",
        "nav:attention",
        "stop-all",
        "delete-completed",
        "nav:sites-home",
        "sites-add",
        "nav:sites-transfers",
        "torbox",
        "torbox-hosters",
        "queues",
        "scheduler",
        "statistics",
        "archive.file",
        "archive.selected",
        "archive.passwordSelected",
        "import-list",
        "export-list",
    ];
    let right_ids = [
        "options",
        "columns",
        "inspector",
        "speed",
        "theme",
        "clean-orphans",
        "browser.diagnostics",
        "update",
        "browser-ext",
        #[cfg(windows)]
        "browser.repair",
        "whats-new",
        "about",
        "exit",
    ];

    for id in left_ids {
        assert!(hits.contains_key(id), "missing left-column hit for {id}");
    }
    for id in right_ids {
        assert!(hits.contains_key(id), "missing right-column hit for {id}");
    }

    // Left and right columns are strictly side-by-side with zero horizontal overlap.
    let left_right = hits["add"].right();
    let right_left = hits["options"].x;
    assert!(
        left_right < right_left,
        "left column ({left_right}) overlaps right column ({right_left})"
    );
    for id in left_ids {
        assert!((hits[id].x - hits["add"].x).abs() < 0.5, "{id} misaligned");
    }
    for id in right_ids {
        assert!(
            (hits[id].x - hits["options"].x).abs() < 0.5,
            "{id} misaligned"
        );
    }

    // Top rows of both columns align horizontally under their section headings.
    assert!(
        (hits["add"].y - hits["options"].y).abs() < 0.5,
        "column tops should align: add={}, options={}",
        hits["add"].y,
        hits["options"].y
    );

    // Section transitions add a visible eyebrow + rule gap (larger than adjacent rows).
    let intra_step = hits["container-import"].y - hits["add"].bottom();
    let inter_section_left = hits["nav:sites-home"].y - hits["delete-completed"].bottom();
    let inter_section_right = hits["clean-orphans"].y - hits["theme"].bottom();
    assert!(intra_step.abs() < 0.5);
    assert!(inter_section_left > 20., "expected section gap on left");
    assert!(inter_section_right > 20., "expected section gap on right");

    // Verify icons, eyebrow heading, and column divider actually draw pixels.
    let add_icon = Rect::new(
        hits["add"].x + 6.,
        hits["add"].y + 4.,
        20.,
        hits["add"].h - 8.,
    );
    assert!(
        has_variation(&region_bytes(&dark_bmp, add_icon)),
        "expected icon strokes"
    );
    let eyebrow_band = Rect::new(
        hits["add"].x,
        card.y + 7.,
        180.,
        hits["add"].y - card.y - 7.,
    );
    assert!(
        has_variation(&region_bytes(&dark_bmp, eyebrow_band)),
        "expected section heading"
    );
    let divider_band = Rect::new(left_right, card.y + 8., right_left - left_right, 80.);
    assert!(
        has_variation(&region_bytes(&dark_bmp, divider_band)),
        "expected column divider"
    );

    // Light theme renders distinct theme-row pixels ("Use dark theme" + moon vs "Use light theme" + sun).
    let (light_hits, _, light_bmp) = render_with(&mut menu, 1280., 1100., false, &|_| true);
    assert_ne!(
        region_bytes(&dark_bmp, hits["theme"]),
        region_bytes(&light_bmp, light_hits["theme"]),
        "theme row should adapt to dark/light mode"
    );
}

#[test]
fn wide_keyboard_navigation_switches_columns_by_vertical_proximity_and_dismisses_on_tab() {
    let mut menu = Overlay::default();
    menu.open("menu");
    let (hits, _, _) = render_with(&mut menu, 1280., 1100., true, &|id| {
        id != "container-import"
    });

    // Disabled item emits no click hit, but stays inspectable via keyboard and cannot fire.
    assert!(!hits.contains_key("container-import"));

    // First Right from unopened-keyboard jumps to the top of the right column ("options").
    assert_eq!(key(&mut menu, Right), None);
    assert_eq!(menu.focused(), "options");
    assert_eq!(key(&mut menu, Enter).as_deref(), Some("options"));

    // Left returns to the closest-y left-column item ("add").
    assert_eq!(key(&mut menu, Left), None);
    assert_eq!(menu.focused(), "add");

    // Staying on Left when pressing Left again stays in the left column.
    assert_eq!(key(&mut menu, Left), None);
    assert_eq!(menu.focused(), "add");

    // Down into disabled item focuses it, Enter/Space do not fire it.
    key(&mut menu, Down);
    assert_eq!(menu.focused(), "container-import");
    assert_eq!(key(&mut menu, Enter), None);
    assert_eq!(key(&mut menu, Space), None);

    // Move to the bottom of the left column ("export-list"), then press Right:
    // closest right-column item should be the bottom-most right item ("exit").
    while menu.focused() != "export-list" {
        key(&mut menu, Down);
    }
    key(&mut menu, Right);
    assert_eq!(menu.focused(), "exit");

    // Home / End jump to first and last items; Up from first wraps to last.
    key(&mut menu, Home);
    assert_eq!(menu.focused(), "add");
    key(&mut menu, Up);
    assert_eq!(menu.focused(), "exit");
    key(&mut menu, Down);
    assert_eq!(menu.focused(), "add");
    key(&mut menu, End);
    assert_eq!(menu.focused(), "exit");

    // Tab, Shift+Tab, and Escape dismiss the menu; Ctrl+K opens palette.
    assert_eq!(key(&mut menu, Tab).as_deref(), Some("cancel"));
    assert_eq!(
        press(
            &mut menu,
            Tab,
            Mods {
                shift: true,
                ..Default::default()
            }
        )
        .as_deref(),
        Some("cancel")
    );
    assert_eq!(key(&mut menu, Escape).as_deref(), Some("cancel"));
    assert_eq!(
        press(
            &mut menu,
            Char('k'),
            Mods {
                ctrl: true,
                ..Default::default()
            }
        )
        .as_deref(),
        Some("palette")
    );
}

#[test]
fn narrow_viewport_collapses_to_single_column_with_scroll_and_disables_column_jump() {
    let mut menu = Overlay::default();
    menu.open("menu");

    // 540px wide (<= 610px breakpoint) collapses to 314px single column.
    let (hits, card, _) = render(&mut menu, 540., 800.);
    assert!(
        (card.w - 314.).abs() < 1.,
        "expected 314px narrow card, got {}",
        card.w
    );
    assert!(card.h <= 800. * 0.68 + 0.5, "narrow card exceeded 68vh");
    assert!(hits.contains_key("add"));
    // Right-column sections are stacked below left-column sections (off-screen initially).
    assert!(!hits.contains_key("options"));

    // Left/Right do not jump across columns when collapsed into one column.
    key(&mut menu, Down);
    assert_eq!(menu.focused(), "add");
    key(&mut menu, Right);
    assert_eq!(menu.focused(), "add");
    key(&mut menu, Left);
    assert_eq!(menu.focused(), "add");

    // End jumps to "exit" and reveals it into the visible scrolled viewport.
    key(&mut menu, End);
    assert_eq!(menu.focused(), "exit");
    let (scrolled_hits, scrolled_card, _) = render(&mut menu, 540., 800.);
    let exit_r = scrolled_hits.get("exit").expect("exit should be revealed");
    assert!(exit_r.y >= scrolled_card.y && exit_r.bottom() <= scrolled_card.bottom());
    // Same x alignment as the single column.
    assert!((exit_r.x - hits["add"].x).abs() < 0.5);

    // Ultra-narrow viewport (300px) clamps width to 100vw - 28px = 272px.
    let (_, tiny_card, _) = render(&mut menu, 300., 700.);
    assert!(
        (tiny_card.w - 272.).abs() < 1.,
        "expected 272px clamped narrow card, got {}",
        tiny_card.w
    );
}

#[test]
fn short_viewport_compacts_density_scrolls_overflow_and_reserves_scrollbar_gutter() {
    let mut tall = Overlay::default();
    tall.open("menu");
    let (tall_hits, _, _) = render(&mut tall, 1200., 960.);

    let mut short = Overlay::default();
    short.open("menu");
    let (short_hits, short_card, _) = render(&mut short, 1000., 520.);

    // Compact row height at short height vs tall height (clamp(28px, 3.8vh, 34px)).
    assert_eq!(tall_hits["add"].h, 34.);
    assert_eq!(short_hits["add"].h, 28.);

    // Max height respects min(84vh, 100dvh - 96).
    let expected_max = (520_f32 * 0.84).min(520. - 96.);
    assert!(
        short_card.h <= expected_max + 0.5,
        "card height {} exceeded max {}",
        short_card.h,
        expected_max
    );

    // Overflow reserves the 12px scrollbar gutter so right-column hits never overlap the bar.
    let right_hit = short_hits["options"];
    assert!(
        right_hit.right() <= short_card.right() - 19.,
        "right column hit ({}) intrudes on scrollbar track (card right {})",
        right_hit.right(),
        short_card.right()
    );

    // Bottom left item is initially scrolled out; wheel scroll brings it into view.
    assert!(!short_hits.contains_key("export-list"));
    short.event(&Event::Wheel {
        dx: 0.,
        dy: -600.,
        precise: true,
    });
    let (wheeled_hits, _, _) = render(&mut short, 1000., 520.);
    assert!(
        wheeled_hits.contains_key("export-list"),
        "wheel scroll should bring bottom items into view"
    );
}

#[test]
fn queue_shortcuts_stay_in_scheduling_section_and_queue_menu_remains_single_column() {
    let settings = json!({"queues": [
        {"id": 7, "name": "Night", "generation": "01010101-0000-4000-8000-000000000001", "isRunning": false}
    ]});

    // Main menu places dynamic quickQueue shortcuts right under Scheduling in the left column.
    let mut main = Overlay::default();
    main.open("menu");
    main.add_queues(&settings, &[]);
    let (hits, _, _) = render(&mut main, 1280., 1100.);
    let queues = hits["queues"];
    let quick = hits["quickQueue:0"];
    let scheduler = hits["scheduler"];
    assert!((quick.x - queues.x).abs() < 0.5);
    assert!(quick.y >= queues.bottom() - 0.5 && quick.bottom() <= scheduler.y + 0.5);
    assert!(quick.right() < hits["options"].x);

    // Toolbar queueMenu stays compact single-column.
    let mut qm = Overlay::default();
    qm.open("queueMenu");
    qm.add_queues(&settings, &[]);
    let (qm_hits, qm_card, _) = render(&mut qm, 1280., 900.);
    assert!(
        qm_card.w < 300.,
        "queueMenu should remain narrow single-column"
    );
    assert_eq!(qm_hits.len(), 3);
    assert!(qm_hits.contains_key("scheduler"));
    assert!(qm_hits.contains_key("queues"));
    assert!(qm_hits.contains_key("quickQueue:0"));
}

#[test]
fn tab_near_right_edge_flips_menu_inside_window_bounds() {
    let mut menu = Overlay::default();
    menu.open("menu");
    let right_tab = Rect::new(955., 10., 31., 30.);
    menu.attach(&[(right_tab, "menu".into())], "", None);
    let (_, card, _) = render(&mut menu, 1000., 800.);
    assert!(card.x >= 0., "card x {} went off left edge", card.x);
    assert!(
        card.right() <= 1000. + 0.5,
        "card right {} went off right edge",
        card.right()
    );
}

fn render_ordered(
    overlay: &mut Overlay,
    w: f32,
    h: f32,
    enabled: &dyn Fn(&str) -> bool,
) -> Vec<(Rect, String)> {
    let mut bitmap = Bitmap::new(w.ceil() as u32, h.ceil() as u32);
    let mut gfx = Gfx::new();
    let mut hits = Vec::new();
    overlay.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., w, h),
        &List::default(),
        &[],
        true,
        enabled,
        &mut |rect, id| hits.push((rect, id.to_owned())),
    );
    hits
}

fn target(hits: &[(Rect, String)], x: f32, y: f32) -> &str {
    hits.iter()
        .rev()
        .find(|(r, _)| r.contains(x, y))
        .map_or("", |(_, id)| id.as_str())
}

#[test]
fn main_menu_card_noop_blocks_dismiss_on_headings_blank_space_and_disabled_items() {
    let mut menu = Overlay::default();
    menu.open("menu");
    let enabled = |id: &str| id != "container-import";

    // Wide two-column menu.
    let ordered = render_ordered(&mut menu, 1280., 1100., &enabled);
    let noop_pos = ordered
        .iter()
        .position(|(_, id)| id == "noop")
        .expect("main menu card should register a noop hit");
    let card = ordered[noop_pos].0;
    let first_row_pos = ordered
        .iter()
        .position(|(_, id)| id != "overlay:backdrop" && id != "noop")
        .expect("expected active row hits");
    assert!(
        noop_pos < first_row_pos,
        "noop hit ({noop_pos}) must precede row hits ({first_row_pos})"
    );

    let find = |name: &str| {
        ordered
            .iter()
            .find(|(_, id)| id == name)
            .unwrap_or_else(|| panic!("missing hit for {name}"))
            .0
    };
    let add = find("add");
    let palette = find("palette");
    let delete_completed = find("delete-completed");
    let sites_home = find("nav:sites-home");
    let options = find("options");
    let exit = find("exit");

    // Active rows win over the card noop.
    assert_eq!(target(&ordered, add.cx(), add.cy()), "add");
    assert_eq!(target(&ordered, palette.cx(), palette.cy()), "palette");
    assert_eq!(target(&ordered, options.cx(), options.cy()), "options");
    assert_eq!(target(&ordered, exit.cx(), exit.cy()), "exit");

    // Disabled item ("container-import" sits between "add" and "palette") resolves to noop.
    assert!(!ordered.iter().any(|(_, id)| id == "container-import"));
    let disabled_y = (add.bottom() + palette.y) / 2.;
    assert_eq!(target(&ordered, add.cx(), disabled_y), "noop");

    // Section headings, section transition gap, column divider, and trailing blank space resolve to noop.
    let top_heading_y = (card.y + add.y) / 2.;
    assert_eq!(target(&ordered, add.cx(), top_heading_y), "noop");
    assert_eq!(target(&ordered, options.cx(), top_heading_y), "noop");
    let inter_section_y = (delete_completed.bottom() + sites_home.y) / 2.;
    assert_eq!(target(&ordered, add.cx(), inter_section_y), "noop");
    let divider_x = (add.right() + options.x) / 2.;
    assert_eq!(target(&ordered, divider_x, add.cy()), "noop");
    assert!(exit.bottom() + 20. < card.bottom());
    assert_eq!(
        target(&ordered, exit.cx(), (exit.bottom() + card.bottom()) / 2.),
        "noop"
    );

    // Clicking outside the card still hits overlay:backdrop to dismiss.
    assert_eq!(
        target(&ordered, card.right() + 20., card.cy()),
        "overlay:backdrop"
    );

    // Narrow single-column menu also shields headings, padding, and disabled items.
    let narrow = render_ordered(&mut menu, 540., 800., &enabled);
    let narrow_card = narrow
        .iter()
        .find(|(_, id)| id == "noop")
        .expect("narrow main menu should emit noop")
        .0;
    let narrow_add = narrow.iter().find(|(_, id)| id == "add").unwrap().0;
    let narrow_palette = narrow.iter().find(|(_, id)| id == "palette").unwrap().0;
    assert_eq!(target(&narrow, narrow_add.cx(), narrow_add.cy()), "add");
    assert_eq!(
        target(
            &narrow,
            narrow_add.cx(),
            (narrow_card.y + narrow_add.y) / 2.
        ),
        "noop"
    );
    assert_eq!(
        target(
            &narrow,
            narrow_add.cx(),
            (narrow_add.bottom() + narrow_palette.y) / 2.
        ),
        "noop"
    );
    assert_eq!(target(&narrow, narrow_card.x + 2., narrow_add.cy()), "noop");
    assert_eq!(
        target(&narrow, narrow_card.right() + 20., narrow_card.cy()),
        "overlay:backdrop"
    );
}
