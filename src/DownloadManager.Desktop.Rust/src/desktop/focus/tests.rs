use super::*;

fn shell(ids: &[&str]) -> Desktop {
    Desktop {
        online: true,
        active: "all".into(),
        hits: ids
            .iter()
            .map(|id| (Rect::default(), (*id).into()))
            .collect(),
        ..Default::default()
    }
}

#[test]
fn graph_and_inspector_shortcuts_respect_text_focus_modifiers_and_repeats() {
    let mut ui = shell(&["speed", "inspector"]);
    for ch in ['g', 'i'] {
        let key = KeyName::Char(ch);
        ui.searching = true;
        assert!(!ui.focus_key(key.clone(), Mods::default(), false));
        ui.searching = false;
        ui.file_search = true;
        assert!(!ui.focus_key(key.clone(), Mods::default(), false));
        ui.file_search = false;
        for mods in [
            Mods {
                ctrl: true,
                ..Default::default()
            },
            Mods {
                alt: true,
                ..Default::default()
            },
            Mods {
                shift: true,
                ..Default::default()
            },
        ] {
            ui.focus_key(key.clone(), mods, false);
        }
        ui.focus_key(key.clone(), Mods::default(), true);
        assert!(!ui.hide_inspector && !ui.graph);
        assert!(ui.focus_key(key.clone(), Mods::default(), false));
        assert_eq!((ui.graph, ui.hide_inspector), (ch == 'g', ch == 'i'));
        assert!(ui.focus_key(key, Mods::default(), false));
    }
}

#[test]
fn space_reveals_stopped_row_details_only_for_the_live_single_selection() {
    let mut ui = shell(&["row:a"]);
    ui.list_focus = true;
    ui.key_focus = "row:a".into();
    ui.jobs = vec![json!({"id":"a","state":"failed"})];
    ui.list.focus = Some("a".into());
    ui.hide_inspector = true;
    assert!(ui.focus_key(KeyName::Space, Mods::default(), false));
    assert!(ui.hide_inspector);
    ui.list.selected.insert("a".into());
    assert!(ui.focus_key(KeyName::Space, Mods::default(), true));
    assert!(ui.hide_inspector);
    assert!(ui.focus_key(KeyName::Space, Mods::default(), false));
    assert!(!ui.hide_inspector);
}

#[test]
fn tab_and_enter_reach_archive_notice_without_a_download_selected() {
    let mut ui = shell(&[
        "menu",
        "nav:all",
        "archive.noticePassword:a",
        "archive.dismiss:a",
        "sort:name",
    ]);
    ui.archive
        .update(&[json!({"id":"a","name":"parts.zip","state":"failed","needsPassword":true})]);
    ui.set_shell_focus("sort:name");
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    assert!(ui.focus_key(KeyName::Tab, shift, false));
    assert_eq!(ui.key_focus, "archive.dismiss:a");
    assert!(ui.focus_key(KeyName::Tab, shift, false));
    assert_eq!(ui.key_focus, "archive.noticePassword:a");
    assert!(ui.focus_key(KeyName::Enter, Mods::default(), false));
    assert!(ui.archive.inline());
}

#[test]
fn tab_enters_graph_and_header_without_exposing_delete() {
    let mut ui = shell(&["menu", "nav:all", "sort:size", "row:a", "graph:60", "speed"]);
    ui.jobs = vec![json!({"id":"a"})];
    ui.select_shell_row("row:a", Mods::default());
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    assert!(ui.focus_key(KeyName::Tab, shift, false));
    assert!(!ui.list_focus);
    assert_eq!(ui.lifecycle.header, "sort:size");
    let original = ui.list.layout();
    assert!(ui.focus_key(KeyName::Right, shift, false));
    assert_ne!(ui.list.layout(), original);
    assert!(!ui.focus_key(KeyName::Delete, Mods::default(), false));
    assert_eq!(ui.key_focus, "sort:size");
    assert!(ui.focus_key(KeyName::F(6), Mods::default(), false));
    assert_eq!(ui.key_focus, "speed");
    assert!(ui.focus_key(KeyName::Tab, Mods::default(), false));
    assert_eq!(ui.key_focus, "graph:60");
    assert!(ui.lifecycle.header.is_empty());
}

#[test]
fn package_reveal_follows_live_membership_and_forgets_detached_segments() {
    let mut ui = shell(&["package:p"]);
    ui.jobs = vec![
        json!({"id":"a"}),
        json!({"id":"b"}),
        json!({"id":"c"}),
        json!({"id":"d","state":"downloading"}),
    ];
    ui.groups(&json!([{"id":"p","jobIds":["a","b"]}]));
    ui.select_shell_row("package:p", Mods::default());
    assert_eq!(ui.detail_id(), Some("a"));
    ui.inspector.segments = json!([{"start":42}]);
    ui.broadcast("groups.changed", json!([{"id":"p","jobIds":["c","b","d"]}]));
    assert_eq!(ui.detail_id(), Some("d"));
    assert!(ui.inspector.segments.is_null());
    ui.broadcast("groups.changed", json!([{"id":"p","jobIds":["c","b"]}]));
    assert_eq!(ui.detail_id(), Some("c"));
    ui.broadcast("groups.changed", json!([{"id":"p","jobIds":["missing"]}]));
    assert_eq!(ui.detail_id(), None);
}

#[test]
fn package_primary_toggles_and_context_returns_to_package() {
    let mut ui = shell(&["package:p"]);
    ui.jobs = vec![json!({"id":"a"}), json!({"id":"b"})];
    ui.list.groups = vec![json!({"id":"p","jobIds":["a","b"]})];
    ui.select_shell_row("package:p", Mods::default());
    assert_eq!(ui.list.package.as_deref(), Some("p"));
    let collapsed = ui.list.layout();
    assert!(ui.focus_key(KeyName::Enter, Mods::default(), false));
    assert_ne!(ui.list.layout(), collapsed);
    ui.primary_row();
    assert_eq!(ui.list.layout(), collapsed);
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    assert!(ui.focus_key(KeyName::F(10), shift, false));
    assert!(ui.overlay.visible());
    assert!(!ui.focus_key(KeyName::Tab, Mods::default(), false));
    ui.overlay.close();
    ui.list_focus = false;
    ui.restore_shell_focus();
    assert!(ui.list_focus);
    assert_eq!(ui.key_focus, "package:p");
}

#[test]
fn provider_selection_is_ordered_and_never_falls_through_to_local_delete() {
    let mut ui = shell(&["provider:b", "provider:a"]);
    ui.list.provider = vec![
        json!({"id":"b","provider":"torbox"}),
        json!({"id":"a","provider":"torbox"}),
    ];
    ui.list.selected.insert("local".into());
    ui.select_shell_row("provider:a", Mods::default());
    ui.select_shell_row(
        "provider:b",
        Mods {
            ctrl: true,
            ..Default::default()
        },
    );
    assert!(ui.list.selected.is_empty());
    assert_eq!(
        ui.waiting_command("check").as_deref(),
        Some("provider:waiting:check:b,a")
    );
    ui.list.provider.remove(0);
    assert!(ui.waiting_command("remove").is_none());
    assert!(ui.focus_key(KeyName::Delete, Mods::default(), false));
    assert!(ui.removal.is_empty() && !ui.overlay.visible());
}

#[test]
fn waiting_range_scrolls_beyond_hits_and_stops_before_local_jobs() {
    let mut ui = shell(&["provider:a", "provider:b"]);
    ui.hits
        .push((Rect::new(0., 0., 400., 2. * list::ROW), "list:blank".into()));
    ui.list.provider = vec![
        json!({"id":"a","provider":"torbox"}),
        json!({"id":"gone","provider":"torbox","state":"removed"}),
        json!({"id":"b","provider":"torbox"}),
        json!({"id":"c","provider":"torbox"}),
    ];
    ui.jobs = vec![json!({"id":"local"})];
    ui.select_shell_row("provider:a", Mods::default());
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    assert!(ui.focus_key(KeyName::Down, shift, false));
    assert!(ui.focus_key(KeyName::Down, shift, true));
    assert_eq!(ui.key_focus, "provider:c");
    assert_eq!(ui.list.scroll_y, list::ROW);
    assert!(ui.focus_key(KeyName::Down, shift, true));
    assert_eq!(
        ui.waiting_command("check").as_deref(),
        Some("provider:waiting:check:a,b,c")
    );
    assert!(!ui.focus_key(KeyName::Down, Mods::default(), false));
    assert!(ui.focus_key(KeyName::Up, shift, false));
    assert_eq!(
        ui.waiting_command("check").as_deref(),
        Some("provider:waiting:check:a,b")
    );
    assert!(ui.focus_key(KeyName::Up, shift, false));
    assert_eq!(ui.list.scroll_y, 0.);
    assert!(ui.list.selected.is_empty());
    ui.select_shell_row("provider:c", shift);
    assert_eq!(ui.list.provider_selected.len(), 3);
    ui.select_shell_row("provider:b", shift);
    assert_eq!(
        ui.waiting_command("check").as_deref(),
        Some("provider:waiting:check:a,b")
    );
}

#[test]
fn waiting_ctrl_selection_uses_filtered_rows_and_never_toggles_on_repeat() {
    let mut ui = shell(&["provider:a"]);
    ui.list.provider = vec![
        json!({"id":"a","provider":"torbox"}),
        json!({"id":"started","provider":"torbox","state":"localStarted"}),
        json!({"id":"invalid"}),
        json!({"id":"b","provider":"torbox"}),
        json!({"id":"c","provider":"torbox"}),
    ];
    ui.select_shell_row("provider:a", Mods::default());
    let ctrl = Mods {
        ctrl: true,
        ..Default::default()
    };
    assert!(ui.focus_key(KeyName::Down, ctrl, false));
    assert_eq!(ui.key_focus, "provider:b");
    assert!(ui.waiting_command("remove").is_none());
    assert_eq!(
        ui.waiting_command("menu").as_deref(),
        Some("provider:waiting:menu:a")
    );
    assert!(ui.focus_key(KeyName::Space, ctrl, false));
    assert!(ui.focus_key(KeyName::Space, ctrl, true));
    assert!(ui.focus_key(KeyName::Space, ctrl, false));
    assert_eq!(
        ui.waiting_command("menu").as_deref(),
        Some("provider:waiting:menu:a")
    );
    assert!(ui.waiting_command("remove").is_none());
    assert!(ui.focus_key(KeyName::Space, ctrl, false));
    assert_eq!(
        ui.waiting_command("check").as_deref(),
        Some("provider:waiting:check:a,b")
    );
    ui.searching = true;
    assert!(!ui.focus_key(KeyName::Char('a'), ctrl, false));
    assert_eq!(ui.list.provider_selected.len(), 2);
    ui.searching = false;
    ui.hits.clear();
    ui.jobs = vec![json!({"id":"local"})];
    ui.restore_shell_focus();
    assert_eq!(ui.key_focus, "provider:b");
    assert!(ui.focus_key(KeyName::Char('a'), ctrl, false));
    assert_eq!(
        ui.waiting_command("check").as_deref(),
        Some("provider:waiting:check:a,b,c")
    );
    assert!(ui.focus_key(KeyName::Space, ctrl, false));
    assert!(!ui.list.provider_selected.contains("b"));
    assert!(ui.list.provider_selected.contains("a"));
    assert!(ui.list.provider_selected.contains("c"));
    assert_eq!(
        ui.waiting_command("menu").as_deref(),
        Some("provider:waiting:menu:a,c")
    );
    for action in ["enter", "remove", "check"] {
        assert!(ui.waiting_command(action).is_none());
    }
}

#[test]
fn inspector_paging_clamps_and_shortcuts_respect_text_fields() {
    let mut ui = shell(&["inspector.tab:0"]);
    ui.set_shell_focus("inspector.tab:0");
    ui.pane.h = 248.;
    ui.inspector.max_scroll = 320.;
    for (key, expected) in [
        (KeyName::PageDown, 200.),
        (KeyName::End, 320.),
        (KeyName::PageUp, 120.),
        (KeyName::Home, 0.),
    ] {
        assert!(ui.focus_key(key, Mods::default(), false));
        assert_eq!(ui.inspector.scroll, expected);
    }
    let chord = Mods {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    ui.file_search = true;
    assert!(!ui.focus_key(KeyName::Char('s'), chord, false));
    ui.file_search = false;
    ui.searching = true;
    assert!(!ui.focus_key(KeyName::Char('o'), chord, false));
    ui.searching = false;
    assert_eq!(ui.list.sort, None);
    for _ in 0..2 {
        assert!(ui.focus_key(KeyName::Char('s'), chord, false));
        assert_eq!(ui.list.sort, Some("size"));
        assert!(ui.list.descending);
    }
}
