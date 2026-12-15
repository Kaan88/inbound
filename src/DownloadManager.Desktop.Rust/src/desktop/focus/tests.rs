use super::*;

fn shell(ids: &[&str]) -> Desktop {
    let mut ui = Desktop::default();
    ui.online = true;
    ui.active = "all".into();
    ui.hits = ids
        .iter()
        .map(|id| (Rect::default(), (*id).into()))
        .collect();
    ui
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
    ui.list.provider = vec![json!({"id":"b"}), json!({"id":"a"})];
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
