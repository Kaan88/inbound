use inbound_desktop::{access, list::List};
use mdshared_ui::{
    a11y::{
        self, Tree,
        accesskit::{Action, Role},
        id,
    },
    gfx::Rect,
};
use serde_json::json;

fn hits(keys: &[&str]) -> Vec<(Rect, String)> {
    keys.iter()
        .enumerate()
        .map(|(index, key)| (Rect::new(5., index as f32 * 28., 150., 28.), (*key).into()))
        .collect()
}

#[test]
fn confirmation_without_checkbox_keeps_a_named_modal_and_safe_footer_focus() {
    for (primary, dialog, title, action_label, safe_label) in [
        (
            "confirm.remove",
            "delete.dialog",
            "Remove completed downloads from the list?",
            "Remove from list",
            "Cancel",
        ),
        (
            "confirm.cancelJob",
            "cancel-download.dialog",
            "Cancel download?",
            "Cancel download",
            "Keep it",
        ),
        (
            "confirm.cancelPackage",
            "cancel-package.dialog",
            "Cancel package?",
            "Cancel package",
            "Keep downloading",
        ),
        (
            "confirm.discardOptions",
            "discard.dialog",
            "Discard changes?",
            "Discard",
            "Keep",
        ),
    ] {
        let hits = hits(&["overlay:backdrop", "cancel", primary, "cancel"]);
        let mut tree = Tree::new(id("root"));
        tree.begin();
        let focus = access::build(
            &mut tree,
            1.,
            &hits,
            &[],
            &List::default(),
            "cancel",
            access::View::default(),
        );
        assert_eq!(focus, id("cancel"));
        let cancel = tree.get_mut(focus).unwrap();
        assert_eq!(cancel.label(), Some(safe_label));
        assert_eq!(cancel.bounds(), Some(a11y::bounds(hits[3].0)));
        let modal = tree.get_mut(id(dialog)).unwrap();
        assert_eq!(modal.role(), Role::Dialog);
        assert!(modal.is_modal());
        assert_eq!(modal.label(), Some(title));
        assert!(modal.children().contains(&focus));
        assert_eq!(
            tree.get_mut(id(primary)).unwrap().label(),
            Some(action_label)
        );
        tree.end(focus);
        assert!(tree.accepts(focus));
        assert_eq!(access::action(&hits, focus).as_deref(), Some("cancel"));
        assert_eq!(access::action(&hits, id("overlay:backdrop")), None);
    }
}

#[test]
fn pointer_only_list_hits_are_not_buttons_or_action_targets() {
    let hits = hits(&[
        "list:blank",
        "list:resize:name",
        "list:thumb-v",
        "list:down",
        "sort:name",
    ]);
    let mut tree = Tree::new(id("root"));
    tree.begin();
    let focus = access::build(
        &mut tree,
        1.,
        &hits,
        &[],
        &List::default(),
        "",
        access::View::default(),
    );
    for key in ["list:blank", "list:resize:name", "list:thumb-v"] {
        assert!(tree.get_mut(id(key)).is_none(), "{key}");
        assert_eq!(access::action(&hits, id(key)), None, "{key}");
    }
    for key in ["list:down", "sort:name"] {
        assert_eq!(tree.get_mut(id(key)).unwrap().role(), Role::Button);
        assert_eq!(access::action(&hits, id(key)).as_deref(), Some(key));
    }
    tree.end(focus);
}

#[test]
fn sidebar_names_and_download_status_do_not_expose_internal_keys() {
    let hits = hits(&[
        "nav:attention",
        "nav:waitTB",
        "nav:tor:files",
        "nav:sites-home",
        "nav:queue:7:internal-queue-identity",
        "nav:remote:remote-a",
        "nav:remote:remote-b",
        "nav:remote:missing-remote",
        "row:fixture",
    ]);
    let jobs = [json!({"id":"fixture","fileName":"Fixture.zip","state":"retryWaiting"})];
    let mut tree = Tree::new(id("root"));
    tree.begin();
    let sites = [
        json!({"id":"remote-b","name":"Team: Archive"}),
        json!({"id":"remote-a","name":"Personal server"}),
    ];
    let view = access::View {
        sites: &sites,
        ..Default::default()
    };
    let focus = access::build(&mut tree, 1., &hits, &jobs, &List::default(), "", view);
    for (key, caption) in [
        ("nav:attention", "Needs attention"),
        ("nav:waitTB", "Waiting for TorBox"),
        ("nav:tor:files", "Waiting for files"),
        ("nav:sites-home", "All remotes"),
        ("nav:queue:7:internal-queue-identity", "Queue"),
        ("nav:remote:remote-a", "Personal server"),
        ("nav:remote:remote-b", "Team: Archive"),
        ("nav:remote:missing-remote", "Remote"),
        ("row:fixture", "Fixture.zip"),
    ] {
        assert_eq!(tree.get_mut(id(key)).unwrap().label(), Some(caption));
    }
    let row = tree.get_mut(id("row:fixture")).unwrap();
    assert_eq!(row.role(), Role::ListBoxOption);
    assert_eq!(row.description(), Some("waiting to retry"));
    tree.end(focus);
}

#[test]
fn bulk_controls_announce_the_label_in_their_toolbar_or_drawer() {
    for (keys, expected) in [
        (
            &["sites.bulk:pause", "sites.transfers"][..],
            &["Pause transfers"][..],
        ),
        (
            &[
                "sites.transfers",
                "sites.bulk:pause",
                "sites.bulk:resume",
                "sites.bulk:retry",
                "sites.bulk:clear",
            ],
            &["Pause all", "Resume all", "Retry all", "Clear done"],
        ),
        (
            &["sites.bulk:resume", "sites.transfers"],
            &["Resume transfers"],
        ),
    ] {
        let hits = hits(keys);
        let mut tree = Tree::new(id("root"));
        tree.begin();
        let focus = access::build(
            &mut tree,
            1.,
            &hits,
            &[],
            &List::default(),
            "",
            access::View::default(),
        );
        for (key, label) in keys
            .iter()
            .filter(|key| key.starts_with("sites.bulk:"))
            .zip(expected)
        {
            assert_eq!(tree.get_mut(id(key)).unwrap().label(), Some(*label));
            assert_eq!(access::action(&hits, id(key)).as_deref(), Some(*key));
        }
        tree.end(focus);
    }
}

#[test]
fn search_inputs_have_bounds_and_writable_redacted_values_without_click_actions() {
    let toolbar = hits(&["search", "palette"]);
    let palette = hits(&["overlay:backdrop", "columns"]);
    let palette_bounds = Rect::new(100., 112., 520., 45.);
    for (key, label, hits, bounds, view) in [
        (
            "search",
            "Search downloads",
            &toolbar,
            toolbar[0].0,
            access::View {
                search_enabled: true,
                ..Default::default()
            },
        ),
        (
            "palette.query",
            "Search commands",
            &palette,
            palette_bounds,
            access::View {
                palette_query: Some(palette_bounds),
                ..Default::default()
            },
        ),
    ] {
        let mut tree = Tree::new(id("root"));
        tree.begin();
        let focus = access::build(&mut tree, 1., hits, &[], &List::default(), key, view);
        assert_eq!(focus, id(key));
        let input = tree.get_mut(focus).unwrap();
        assert_eq!(input.role(), Role::SearchInput);
        assert_eq!(input.label(), Some(label));
        assert_eq!(input.bounds(), Some(a11y::bounds(bounds)));
        assert_eq!(input.value(), Some(""));
        assert!(input.supports_action(Action::Focus));
        assert!(input.supports_action(Action::SetValue));
        assert!(!input.supports_action(Action::Click));
        assert_eq!(access::action(hits, focus), None);
        tree.end(focus);
    }
}
