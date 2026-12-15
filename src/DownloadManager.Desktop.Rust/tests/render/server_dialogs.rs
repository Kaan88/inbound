use super::*;
use inbound_desktop::servers::Servers;

const NAS: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PI: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn servers(active: Option<&str>) -> Servers {
    let mut dialog = Servers::default();
    dialog.load(&[
        json!({"name":"home-nas.lan","id":NAS,"address":"http://home-nas.lan:8080","capabilities":["folders"]}),
        json!({"name":"garage-pi","id":PI,"address":"http://192.168.1.23:8080"})
    ],active);
    dialog
}

fn capture(
    canvas: &mut Canvas,
    ui: &mut Desktop,
    dialog: &mut Servers,
    scene: &str,
) -> Vec<String> {
    canvas.draw(ui);
    let mut hits = Vec::new();
    dialog.draw(
        &mut Painter::new(&mut canvas.bitmap, &mut canvas.gfx, canvas.scale),
        Rect::new(0., 46., 1600., 926.),
        true,
        &mut |_, id| hits.push(id.to_owned()),
    );
    assert!(!hits.is_empty(), "{scene} has no controls");
    canvas.save(scene);
    hits
}

#[test]
fn active_row_cannot_enter_edit_or_removal_and_other_rows_stay_editable() {
    let mut ui = http_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    let mut dialog = servers(Some(NAS));
    dialog.open("servers-list");
    dialog.action(&format!("server.select:{NAS}"));
    let hits = capture(&mut canvas, &mut ui, &mut dialog, "servers-active");
    for id in ["server.edit", "server.remove"] {
        assert!(!hits.iter().any(|hit| hit == id));
        dialog.action(id);
    }
    assert!(dialog.action("server.confirm").is_none());
    assert!(dialog.action("server.save").is_none());
    dialog.action(&format!("server.select:{PI}"));
    dialog.action("server.edit");
    assert_eq!(dialog.action("server.save").unwrap().1["id"], PI);
}

#[test]
fn remote_failure_actions_distinguish_retry_from_pairing() {
    let mut canvas = Canvas::new(1.);
    for (state, expected) in [
        ("error", vec!["retry", "edit-server", "local"]),
        ("rejected", vec!["pair-again", "local"]),
        ("disconnected", vec!["retry"]),
    ] {
        let mut hits = Vec::new();
        inbound_desktop::workspace::banner(
            &mut Painter::new(&mut canvas.bitmap, &mut canvas.gfx, canvas.scale),
            Rect::new(0., 46., 1600., 43.),
            state,
            "Home",
            true,
            &mut |_, id| hits.push(id.to_owned()),
        );
        assert_eq!(hits, expected);
    }
}

#[test]
fn server_selection_remove_and_pair_can_be_cancelled() {
    let mut ui = http_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    let mut dialog = servers(None);
    dialog.open("servers-switch");
    let hits = capture(&mut canvas, &mut ui, &mut dialog, "servers-switch");
    assert!(hits.contains(&"server.list".to_owned()));
    dialog.action("server.list");
    dialog.action(&format!("server.select:{NAS}"));
    capture(&mut canvas, &mut ui, &mut dialog, "servers-list");
    dialog.action(&format!("server.select:{PI}"));
    assert!(dialog.action("server.remove").is_none());
    let hits = capture(&mut canvas, &mut ui, &mut dialog, "confirm-server");
    assert!(hits.contains(&"server.confirm".to_owned()));
    assert!(dialog.action("server.cancel").is_none());
    dialog.action("server.add");
    assert!(
        dialog.action("server.save").is_none(),
        "blank form must not start pairing"
    );
    dialog.action("server.cancel");
    dialog.action("server.cancel");
    assert!(!dialog.visible());
}

#[test]
fn remove_confirmation_targets_match_the_mockup_and_lock_while_pending() {
    for scale in [1., 1.5] {
        let mut canvas = Canvas::new(scale);
        let mut dialog = servers(None);
        dialog.open("servers-list");
        dialog.action(&format!("server.select:{PI}"));
        assert!(dialog.action("server.remove").is_none());
        let mut targets = |dialog: &mut Servers| {
            let mut hits = Vec::new();
            dialog.draw(
                &mut Painter::new(&mut canvas.bitmap, &mut canvas.gfx, canvas.scale),
                Rect::new(0., 46., 1600., 926.),
                true,
                &mut |r, id| hits.push((r, id.to_owned())),
            );
            hits
        };
        let hits = targets(&mut dialog);
        for (id, x, y) in [
            ("server.cancel", 1026., 448.),
            ("server.confirm", 931., 570.),
            ("server.cancel", 1009., 570.),
        ] {
            assert!(hits.iter().any(|(r, action)| {
                action == id && (r.cx() - x).abs() < 1. && (r.cy() - y).abs() < 1.
            }));
        }
        let (kind, body) = dialog.action("server.confirm").unwrap();
        assert_eq!(kind, "server.remove");
        assert_eq!(body, json!({"id":PI}));
        assert!(targets(&mut dialog).is_empty());
        assert!(dialog.action("server.confirm").is_none());
    }
}

#[test]
fn add_server_requires_consent_and_only_pairing_sends_the_password() {
    let mut ui = http_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    let mut dialog = servers(None);
    dialog.open("server-add");
    let password = "mock-input";
    assert!(dialog.prefill_pairing("home-nas.lan", "http://home-nas.lan:8080", password));
    assert!(dialog.action("server.http").is_none());
    let hits = capture(&mut canvas, &mut ui, &mut dialog, "server-add");
    for id in ["server.http", "server.test", "server.save", "server.cancel"] {
        assert!(hits.iter().any(|hit| hit == id), "missing {id}");
    }

    // Inspect the emitted commands locally; no transport is attached.
    let (kind, probe) = dialog.action("server.test").unwrap();
    assert_eq!(kind, "server.test");
    assert_eq!(
        probe,
        json!({"address":"http://home-nas.lan:8080/", "plainHttpConfirmed":true})
    );
    dialog.reply(
        "server.test",
        &json!({"ok":true,"serverName":"home-nas.lan"}),
    );

    // A successful probe cannot stand in for current consent.
    dialog.action("server.http");
    assert!(dialog.action("server.test").is_none());
    assert!(dialog.action("server.save").is_none());
    dialog.action("server.http");
    let (kind, save) = dialog.action("server.save").unwrap();
    assert_eq!(kind, "server.save");
    assert!(save["id"].is_null());
    assert_eq!(save["name"], "home-nas.lan");
    assert_eq!(save["address"], probe["address"]);
    assert_eq!(save["plainHttpConfirmed"], true);
    assert_eq!(save["password"], password);
    dialog.reply("server.save", &json!({"ok":false}));
    assert!(
        dialog.action("server.save").is_none(),
        "password was reused"
    );
    dialog.action("server.cancel");
    assert!(dialog.visible());
    dialog.action("server.discard");
    assert!(!dialog.visible());
}

#[test]
fn failed_child_browse_does_not_select_the_child() {
    let mut ui = http_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    let mut dialog = servers(Some(NAS));
    dialog.open("server-folder");
    let id = dialog.take_action().unwrap();
    assert_eq!(dialog.action(&id).unwrap().0, "folders.browse");
    let folders: Vec<_> = [
        "Compressed",
        "Documents",
        "Music",
        "Programs",
        "Torrents",
        "Video",
    ]
    .iter()
    .map(|n| json!({"name":n,"path":format!("/srv/downloads/{n}")}))
    .collect();
    dialog.reply("folders.browseResult",&json!({"ok":true,"path":"/srv/downloads","folders":folders,"freeBytes":1820000000000_i64,"totalBytes":3640000000000_i64}));
    capture(&mut canvas, &mut ui, &mut dialog, "server-folder");
    let (kind, body) = dialog.action("server.folder:5").unwrap();
    assert_eq!(kind, "folders.browse");
    assert_eq!(body["path"], "/srv/downloads/Video");
    assert!(dialog.take_folder().is_none());
    dialog.reply(
        "folders.browseResult",
        &json!({"ok":false,"error":"Access changed"}),
    );
    assert!(dialog.take_folder().is_none());
    assert!(dialog.visible());
}
