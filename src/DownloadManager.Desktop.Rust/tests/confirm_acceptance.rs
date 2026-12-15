use inbound_desktop::overlay::Overlay;
use mdshared_ui::{
    host::{Event, KeyPress},
    keys::{KeyName, KeyName::*, Mods},
};

fn press(dialog: &mut Overlay, name: KeyName, mods: Mods, repeat: bool) -> Option<String> {
    dialog.event(&Event::Key(KeyPress {
        name: Some(name),
        text: None,
        mods,
        repeat,
    }))
}

fn key(dialog: &mut Overlay, name: KeyName) -> Option<String> {
    press(dialog, name, Mods::default(), false)
}

#[test]
fn arrows_stop_at_dialog_edges_and_modified_keys_cannot_arm_or_accept() {
    let mut dialog = Overlay::default();
    for (id, action) in [
        ("cancel-package", "confirm.cancelPackage"),
        ("cancel-job", "confirm.cancelJob"),
        ("cancel-torrent", "confirm.cancelJob"),
        ("delete-completed", "confirm.remove"),
        ("delete", "confirm.remove"),
    ] {
        dialog.open(id);
        for arrow in [Right, Down] {
            assert_eq!(key(&mut dialog, arrow), None);
            assert_eq!(key(&mut dialog, Enter).as_deref(), Some("cancel"), "{id}");
        }
        for mods in [
            Mods {
                shift: true,
                ..Default::default()
            },
            Mods {
                ctrl: true,
                ..Default::default()
            },
            Mods {
                alt: true,
                ..Default::default()
            },
        ] {
            press(&mut dialog, Left, mods, false);
            assert_eq!(dialog.focused(), "cancel");
            key(&mut dialog, Up);
            assert_eq!(dialog.focused(), action);
            assert_eq!(press(&mut dialog, Enter, mods, false), None);
            assert_eq!(press(&mut dialog, Space, mods, false), None);
            key(&mut dialog, Right);
        }
        key(&mut dialog, Left);
        assert_eq!(press(&mut dialog, Enter, Mods::default(), true), None);
        assert_eq!(key(&mut dialog, Escape).as_deref(), Some("cancel"));
        key(&mut dialog, Up);
        key(&mut dialog, Left);
        let first = if id == "delete" {
            "confirm.toggleFiles"
        } else {
            action
        };
        assert_eq!(dialog.focused(), first);
    }
}

#[test]
fn disk_choice_is_scoped_to_one_selection_and_never_available_for_completed() {
    let mut dialog = Overlay::default();
    let reverse = Mods {
        shift: true,
        ..Default::default()
    };
    dialog.delete(true);
    assert_eq!(dialog.focused(), "cancel");
    press(&mut dialog, Tab, reverse, false);
    assert_eq!(
        key(&mut dialog, Enter).as_deref(),
        Some("confirm.deleteFiles")
    );
    dialog.open("delete-completed");
    dialog.open("confirm.toggleFiles");
    assert_eq!(dialog.focused(), "cancel");
    key(&mut dialog, Tab);
    assert_eq!(key(&mut dialog, Enter).as_deref(), Some("confirm.remove"));
    key(&mut dialog, Tab);
    assert_eq!(dialog.focused(), "cancel");

    dialog.delete(false);
    key(&mut dialog, Left);
    assert_eq!(dialog.focused(), "confirm.remove");
    key(&mut dialog, Left);
    assert_eq!(key(&mut dialog, Space), None);
    assert_eq!(press(&mut dialog, Space, Mods::default(), true), None);
    key(&mut dialog, Down);
    assert_eq!(dialog.focused(), "confirm.deleteFiles");
}

#[cfg(windows)]
#[test]
fn empty_selection_retires_both_pointer_and_keyboard_delete_targets() {
    use inbound_desktop::list::List;
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::{Gfx, Painter, Rect};

    let mut dialog = Overlay::default();
    dialog.delete(true);
    key(&mut dialog, Left);
    let mut hits = Vec::new();
    dialog.draw(
        &mut Painter::new(&mut Bitmap::new(800, 600), &mut Gfx::new(), 1.),
        Rect::new(0., 0., 800., 600.),
        &List::default(),
        &[],
        true,
        &|_| true,
        &mut |_, id| hits.push(id.to_owned()),
    );
    assert!(hits.iter().all(|id| !id.starts_with("confirm.")));
    assert_eq!(dialog.focused(), "cancel");
    key(&mut dialog, Left);
    assert_eq!(dialog.focused(), "cancel");
}
