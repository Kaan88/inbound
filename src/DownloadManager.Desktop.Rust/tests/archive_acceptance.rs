#![cfg(windows)]

use inbound_desktop::archive::{Archive, label};
use mdshared_text::Bitmap;
use mdshared_ui::{
    gfx::{Gfx, Painter, Rect},
    host::KeyPress,
    keys::{KeyName, Mods},
};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Default)]
struct Workflow {
    archive: Archive,
    dark: bool,
}

impl Workflow {
    fn snapshot(&mut self, record: Value) {
        // A linked archive remains in the job list even when the disk record disappears.
        let linked = json!({"id":"linked","state":"completed","jobIds":["job"]});
        if record.is_null() {
            self.archive.update(&[linked]);
        } else {
            self.archive.update(&[linked, record]);
        }
    }

    fn hits(&mut self) -> HashSet<String> {
        let bounds = Rect::new(0., 0., 900., 560.);
        let mut bitmap = Bitmap::new(900, 560);
        let mut gfx = Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut hits = HashSet::new();
        let mut hit = |r: Rect, id: &str| {
            assert!(
                r.w > 0. && r.h > 0. && bounds.contains(r.cx(), r.cy()),
                "{id}"
            );
            hits.insert(id.to_owned());
        };
        let rest = self.archive.bar(&mut p, bounds, self.dark, &mut hit);
        if self.archive.visible() {
            hits.clear();
            self.archive.draw(&mut p, bounds, self.dark, &mut |_, id| {
                hits.insert(id.to_owned());
            });
        } else {
            self.archive.standalone(
                &mut p,
                rest,
                self.dark,
                &[json!({"id":"job"})],
                "",
                &mut hit,
            );
        }
        assert!(!hits.iter().any(|id| id.ends_with(":linked")));
        hits
    }

    fn click(&mut self, id: &str, expected: Option<&str>) {
        let hits = self.hits();
        assert!(hits.contains(id), "missing {id} in {hits:?}");
        assert_eq!(
            self.archive.action(id),
            expected.map(|kind| (kind.to_owned(), json!({"setId":"disk"})))
        );
    }

    fn accepted(&mut self) {
        self.archive
            .reply("archive.actionResult", &json!({"ok":true}));
    }
}

fn record(state: &str) -> Value {
    json!({"id":"disk","name":"sample.zip","directory":"C:\\fixture","jobIds":[],"state":state})
}

#[test]
fn cancel_retry_complete_open_and_confirm_extract_again() {
    let mut ui = Workflow::default();
    let mut waiting = record("waiting");
    waiting["downloadingVolumes"] = json!(["sample.zip.002"]);
    waiting["heldVolumes"] = waiting["downloadingVolumes"].clone();
    assert_eq!(label(&waiting), "Waiting: 1 held");
    ui.snapshot(waiting);
    ui.click("archive.details:disk", None);
    assert!(ui.hits().contains("archive.cancel"));
    ui.snapshot(record("extracting"));
    assert!(!ui.hits().contains("archive.remove"));
    ui.click("archive.cancel", Some("archive.cancel"));
    assert!(!ui.hits().contains("archive.cancel"));
    ui.accepted();
    let mut cancelled = record("failed");
    cancelled["failureKind"] = json!("cancelled");
    assert_eq!(label(&cancelled), "Cancelled");
    ui.snapshot(cancelled);
    ui.click("archive.details:disk", None);
    ui.click("archive.retry", Some("archive.retry"));
    ui.accepted();
    ui.snapshot(record("extracting"));
    let mut done = record("completed");
    done["destination"] = json!("C:\\fixture\\out");
    ui.snapshot(done.clone());
    ui.click("archive.output:disk", None);
    assert_eq!(
        ui.archive.take_folder().as_deref(),
        Some("C:\\fixture\\out")
    );
    assert!(ui.archive.take_folder().is_none());
    ui.snapshot(done);
    assert!(!ui.hits().contains("archive.output:disk"));
    ui.click("archive.details:disk", None);
    ui.click("archive.source", None);
    assert_eq!(ui.archive.take_folder().as_deref(), Some("C:\\fixture"));
    ui.click("archive.retry", None);
    ui.click("archive.confirm", Some("archive.retry"));
    ui.accepted();
    assert!(!ui.archive.visible());
}

#[test]
fn source_removal_retires_repeat_but_preserves_output_and_record_only_deletion() {
    let mut ui = Workflow {
        dark: true,
        ..Default::default()
    };
    let mut done = record("completed");
    done["destination"] = json!("C:\\fixture\\out");
    ui.snapshot(done.clone());
    assert!(!ui.archive.has_notice());
    ui.click("archive.details:disk", None);
    ui.click("archive.retry", None);
    assert!(ui.hits().contains("archive.confirm"));
    done["archivesDeleted"] = json!(true);
    ui.snapshot(done.clone());
    let hits = ui.hits();
    for disabled in ["archive.confirm", "archive.retry", "archive.password"] {
        assert!(!hits.contains(disabled));
        assert!(ui.archive.action(disabled).is_none());
    }
    ui.click("archive.output", None);
    assert_eq!(
        ui.archive.take_folder().as_deref(),
        Some("C:\\fixture\\out")
    );
    ui.click("archive.remove", None);
    ui.click("archive.close", None);
    ui.click("archive.details:disk", None);
    ui.click("archive.remove", None);
    ui.click("archive.confirm", Some("archive.remove"));
    assert!(!ui.hits().contains("archive.confirm"));
    ui.snapshot(Value::Null);
    ui.accepted();
    assert!(ui.hits().is_empty());
}

#[test]
fn remote_completion_offers_details_and_restarted_record_loses_delete_confirmation() {
    let mut ui = Workflow::default();
    ui.archive.configure(true, true);
    ui.snapshot(record("extracting"));
    let mut done = record("completed");
    done["destination"] = json!("/fixture/out");
    ui.snapshot(done);
    assert!(ui.hits().contains("archive.dismissReady"));
    ui.click("archive.details:disk", None);
    let hits = ui.hits();
    assert!(!hits.contains("archive.output") && !hits.contains("archive.source"));
    ui.click("archive.remove", None);
    assert!(ui.hits().contains("archive.confirm"));
    ui.snapshot(record("extracting"));
    assert!(!ui.hits().contains("archive.confirm"));
    assert!(ui.archive.action("archive.confirm").is_none());
    assert!(ui.hits().contains("archive.cancel"));
    assert!(ui.archive.take_folder().is_none());
}

fn render_archive(a: &mut Archive, dark: bool, jobs: &[Value]) -> HashSet<String> {
    let bounds = Rect::new(0., 0., 960., 560.);
    let mut bitmap = Bitmap::new(960, 560);
    let mut gfx = Gfx::new();
    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut hits = HashSet::new();
    let mut hit = |r: Rect, id: &str| {
        assert!(
            r.w > 0. && r.h > 0. && bounds.contains(r.cx(), r.cy()),
            "{id}"
        );
        hits.insert(id.to_owned());
    };
    let rest = a.bar(&mut p, bounds, dark, &mut hit);
    if a.visible() {
        hits.clear();
        a.draw(&mut p, bounds, dark, &mut |r, id| {
            assert!(
                r.w > 0. && r.h > 0. && bounds.contains(r.cx(), r.cy()),
                "{id}"
            );
            hits.insert(id.to_owned());
        });
    } else {
        a.standalone(&mut p, rest, dark, jobs, "", &mut hit);
    }
    hits
}

fn press(a: &mut Archive, name: KeyName, mods: Mods, repeat: bool) -> Option<&'static str> {
    a.key_event(&KeyPress {
        name: Some(name),
        text: None,
        mods,
        repeat,
    });
    a.take_action()
}

#[test]
fn mixed_selection_review_confirms_then_chains_extract_and_unique_retries_with_live_guards() {
    let mut a = Archive::default();
    let jobs = [
        json!({"id":"fresh","fileName":"new.zip"}),
        json!({"id":"note","fileName":"readme.txt"}),
        json!({"id":"busy","fileName":"running.rar"}),
        json!({"id":"retry_j","fileName":"broken.rar"}),
        json!({"id":"p1","fileName":"movie.part1.rar"}),
        json!({"id":"p2","fileName":"movie.part2.rar"}),
    ];
    let sets = [
        json!({"id":"active","name":"running.rar","jobIds":["busy"],"state":"extracting","attempts":1}),
        json!({"id":"failed","name":"broken.rar","jobIds":["retry_j"],"state":"failed","attempts":1}),
        json!({"id":"done","name":"movie.part1.rar","jobIds":["p1","p2"],"state":"completed","attempts":1}),
    ];
    a.update(&sets);
    let ids = ["fresh", "note", "note", "busy", "retry_j", "p1", "p2"];

    // Mixed selection opens Review extraction sheet without issuing any request yet.
    assert!(a.extract_selected(&jobs, ids).is_none());
    assert!(a.visible());
    let hits = render_archive(&mut a, true, &jobs);
    assert!(hits.contains("archive.confirmSelection"));
    assert!(hits.contains("archive.close"));
    assert!(!hits.contains("archive.confirm"));
    assert_eq!(a.focused(), "archive.close");

    // Bounded arrows and modified-key rejection protect the confirmation.
    assert_eq!(press(&mut a, KeyName::Right, Mods::default(), false), None);
    assert_eq!(a.focused(), "archive.close");
    assert_eq!(press(&mut a, KeyName::Left, Mods::default(), false), None);
    assert_eq!(a.focused(), "archive.confirmSelection");
    assert_eq!(press(&mut a, KeyName::Left, Mods::default(), false), None);
    assert_eq!(a.focused(), "archive.confirmSelection");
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
            control: true,
            ..Default::default()
        },
        Mods {
            alt: true,
            ..Default::default()
        },
    ] {
        assert_eq!(press(&mut a, KeyName::Enter, mods, false), None);
        assert_eq!(press(&mut a, KeyName::Space, mods, false), None);
    }
    assert_eq!(press(&mut a, KeyName::Enter, Mods::default(), true), None);

    // Stale selection blocks even the fresh archive.extract request.
    let mut changed_jobs = jobs.clone();
    changed_jobs[0]["fileName"] = json!("renamed.zip");
    assert!(a.confirm_selection(&changed_jobs, ids).is_none());
    assert!(!a.visible() && a.has_notice() && a.next_request().is_none());

    // Re-open review, confirm via keyboard, dispatch in order: extract fresh -> retry failed -> retry done once.
    assert!(a.extract_selected(&jobs, ids).is_none());
    render_archive(&mut a, true, &jobs);
    press(&mut a, KeyName::Left, Mods::default(), false);
    assert_eq!(
        press(&mut a, KeyName::Enter, Mods::default(), false),
        Some("archive.confirmSelection")
    );
    assert_eq!(
        a.confirm_selection(&jobs, ids.into_iter().rev()),
        Some(("archive.extract".into(), json!({"jobIds":["fresh"]})))
    );
    assert!(a.next_request().is_none());
    a.reply(
        "archive.extractResult",
        &json!({"ok":true,"sets":[{"id":"fresh_set","jobIds":["fresh"],"state":"waiting"}]}),
    );
    a.update(&sets);
    assert_eq!(
        a.next_request(),
        Some(("archive.retry".into(), json!({"setId":"failed"})))
    );
    a.reply("archive.actionResult", &json!({"ok":true}));
    a.update(&sets);
    assert_eq!(
        a.next_request(),
        Some(("archive.retry".into(), json!({"setId":"done"})))
    );
    a.reply("archive.actionResult", &json!({"ok":true}));
    assert!(a.next_request().is_none());

    // Partial ignored result stops remaining queued retries and leaves a dismissible notice.
    assert!(a.extract_selected(&jobs, ids).is_none());
    assert_eq!(
        a.confirm_selection(&jobs, ids),
        Some(("archive.extract".into(), json!({"jobIds":["fresh"]})))
    );
    a.reply(
        "archive.extractResult",
        &json!({"ok":true,"sets":[{"id":"fresh_set"}],"ignored":[{"item":"note","reason":"Not an archive."}]}),
    );
    assert!(a.next_request().is_none() && a.has_notice());
    assert!(render_archive(&mut a, false, &jobs).contains("archive.dismissMessage"));
    a.action("archive.dismissMessage");
    assert!(!a.has_notice());
}

#[test]
fn package_password_notice_and_selection_flows_enforce_live_scope_and_forget_guards() {
    let mut a = Archive::default();
    let groups = [
        json!({"id":"pkg","name":"Release","jobIds":["j1","j2"],"hasArchivePassword":true}),
        json!({"id":"plain","name":"Notes","jobIds":["txt"]}),
    ];
    let jobs = [
        json!({"id":"j1","fileName":"disc1.rar","finalFilePath":"C:\\dl\\disc1.rar"}),
        json!({"id":"j2","fileName":"disc2.rar","finalFilePath":"C:\\dl\\disc2.rar"}),
        json!({"id":"early","fileName":"solo.7z.001","finalFilePath":"C:\\dl\\solo.7z.001"}),
        json!({"id":"txt","fileName":"notes.txt","finalFilePath":"C:\\dl\\notes.txt"}),
        json!({"id":"gone","fileName":"old.zip","finalFilePath":"C:\\dl\\old.zip","fileRemovedAfterExtraction":true}),
    ];
    let s1 = json!({"id":"s1","name":"disc1.rar","jobIds":["j1"],"packageId":"pkg",
        "state":"failed","needsPassword":true,"failureKind":"passwordRequired","attempts":1,"updatedAt":"1"});
    let mut s2 = json!({"id":"s2","name":"disc2.rar","jobIds":["j2"],"packageId":"pkg",
        "state":"failed","needsPassword":true,"failureKind":"wrongPassword","attempts":2,"updatedAt":"2"});
    a.update(&[s1.clone(), s2.clone()]);

    // Global notice widens to package password sheet when two siblings need a password.
    let bar_hits = render_archive(&mut a, false, &jobs);
    assert!(bar_hits.contains("archive.noticePassword:s1"));
    assert!(bar_hits.contains("archive.dismiss:s1"));
    a.action_with_groups("archive.noticePassword:s1", &groups);
    assert!(a.visible() && !a.inline());
    let sheet_hits = render_archive(&mut a, false, &jobs);
    assert!(!sheet_hits.contains("archive.submit"));
    assert!(sheet_hits.contains("archive.forget"));
    assert!(sheet_hits.contains("archive.close"));

    // Membership change blocks submission, closes the sheet, and discards typed secret.
    assert!(a.type_text("secret-draft"));
    assert!(render_archive(&mut a, false, &jobs).contains("archive.submit"));
    let mutated_groups = [json!({"id":"pkg","name":"Release","jobIds":["j1","j2","early"]})];
    assert!(
        a.action_with_groups("archive.submit", &mutated_groups)
            .is_none()
    );
    assert!(!a.visible() && a.has_notice());

    // Re-open, reorder snapshots safely, submit package password, verify refusal leaves field empty, then forget.
    a.action_with_groups("archive.noticePassword:s1", &groups);
    assert!(a.visible());
    assert!(!render_archive(&mut a, true, &jobs).contains("archive.submit"));
    assert!(a.type_text("pkg-pass"));
    let mut reordered = groups.clone();
    reordered[0]["jobIds"] = json!(["j2", "j1"]);
    a.update(&[s2.clone(), s1.clone()]);
    assert_eq!(
        a.action_with_groups("archive.submit", &reordered),
        Some((
            "archive.setPassword".into(),
            json!({"packageId":"pkg","password":"pkg-pass"})
        ))
    );
    a.reply(
        "archive.actionResult",
        &json!({"ok":false,"error":"Wrong password."}),
    );
    assert!(a.visible());
    assert!(!render_archive(&mut a, true, &jobs).contains("archive.submit"));
    assert_eq!(
        a.action_with_groups("archive.forget", &reordered),
        Some((
            "archive.setPassword".into(),
            json!({"packageId":"pkg","password":""})
        ))
    );
    a.reply("archive.actionResult", &json!({"ok":true}));
    assert!(!a.visible());

    // Single locked sibling keeps notice set-scoped (inline bar -> More... -> sheet).
    s2["needsPassword"] = json!(false);
    s2["state"] = json!("completed");
    a.update(&[s1.clone(), s2]);
    a.action_with_groups("archive.noticePassword:s1", &groups);
    assert!(a.inline() && !a.visible());
    let inline_hits = render_archive(&mut a, false, &jobs);
    assert!(inline_hits.contains("archive.more") && !inline_hits.contains("archive.submit"));
    assert!(a.type_text("inline-pw"));
    a.action("archive.more");
    assert!(a.visible());
    assert!(render_archive(&mut a, false, &jobs).contains("archive.submit"));
    assert_eq!(
        a.action("archive.submit"),
        Some((
            "archive.setPassword".into(),
            json!({"setId":"s1","password":"inline-pw"})
        ))
    );
    a.reply("archive.actionResult", &json!({"ok":true}));

    // Selection-based passwords: advance filePath with live sync_jobs guard, package, and rejection of invalid selections.
    assert!(a.can_password_selected(&jobs, &groups, None, ["early"]));
    assert!(!a.can_password_selected(&jobs, &groups, None, ["txt"]));
    assert!(!a.can_password_selected(&jobs, &groups, None, ["gone"]));
    assert!(!a.can_password_selected(&jobs, &groups, Some("plain"), ["txt"]));
    assert!(!a.can_password_selected(&jobs, &groups, Some("pkg"), ["j1", "early"]));
    assert!(a.password_selected(&jobs, &groups, None, ["early"]));
    assert!(a.type_text("early-secret"));
    let mut moved_jobs = jobs.clone();
    moved_jobs[2]["finalFilePath"] = json!("C:\\dl\\moved.7z.001");
    a.sync_jobs(&moved_jobs);
    assert!(!a.visible() && a.has_notice());

    assert!(a.password_selected(&jobs, &groups, None, ["early"]));
    assert!(a.type_text("early-secret"));
    assert_eq!(
        a.action("archive.submit"),
        Some((
            "archive.setPassword".into(),
            json!({"filePath":"C:\\dl\\solo.7z.001","password":"early-secret"})
        ))
    );
    a.reply("archive.actionResult", &json!({"ok":true}));
}

#[test]
fn destructive_confirmation_keys_are_bounded_and_reject_modified_keys() {
    let mut a = Archive::default();
    let mut done = record("completed");
    done["destination"] = json!("C:\\fixture\\out");
    a.update(&[done]);

    for (trigger, expected_verb) in [
        ("archive.remove:disk", "archive.remove"),
        ("archive.retry:disk", "archive.retry"),
    ] {
        assert!(a.action(trigger).is_none() && a.visible());
        let hits = render_archive(&mut a, true, &[]);
        assert!(hits.contains("archive.confirm") && hits.contains("archive.close"));
        assert_eq!(a.focused(), "archive.close");

        // Right stops at Cancel; modified Left never arms Confirm.
        assert_eq!(press(&mut a, KeyName::Right, Mods::default(), false), None);
        assert_eq!(a.focused(), "archive.close");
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
                control: true,
                ..Default::default()
            },
            Mods {
                alt: true,
                ..Default::default()
            },
        ] {
            assert_eq!(press(&mut a, KeyName::Left, mods, false), None);
            assert_eq!(a.focused(), "archive.close");
        }

        // Unmodified Left arms Confirm; modified or repeated Enter/Space never accept it.
        assert_eq!(press(&mut a, KeyName::Left, Mods::default(), false), None);
        assert_eq!(a.focused(), "archive.confirm");
        assert_eq!(press(&mut a, KeyName::Left, Mods::default(), false), None);
        assert_eq!(a.focused(), "archive.confirm");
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
                control: true,
                ..Default::default()
            },
            Mods {
                alt: true,
                ..Default::default()
            },
        ] {
            assert_eq!(press(&mut a, KeyName::Enter, mods, false), None);
            assert_eq!(press(&mut a, KeyName::Space, mods, false), None);
        }
        assert_eq!(press(&mut a, KeyName::Enter, Mods::default(), true), None);
        assert_eq!(press(&mut a, KeyName::Space, Mods::default(), true), None);

        // Escape cancels safely; re-opening and using unmodified Space accepts.
        assert_eq!(press(&mut a, KeyName::Escape, Mods::default(), false), None);
        assert!(!a.visible());
        a.action(trigger);
        render_archive(&mut a, true, &[]);
        press(&mut a, KeyName::Left, Mods::default(), false);
        assert_eq!(
            press(&mut a, KeyName::Space, Mods::default(), false),
            Some("archive.confirm")
        );
        assert_eq!(
            a.action("archive.confirm"),
            Some((expected_verb.into(), json!({"setId":"disk"})))
        );
        a.reply("archive.actionResult", &json!({"ok":true}));
    }
}

#[test]
fn disk_and_server_archive_extraction_and_fast_completion_notice() {
    // 1. Local disk extraction, advance password, and fast-completion ready notice.
    let mut local = Archive::default();
    local.update(&[]);
    local.action("archive.file");
    let hits = render_archive(&mut local, false, &[]);
    assert!(hits.contains("archive.browseLocal"));
    assert!(!hits.contains("archive.submit") && !hits.contains("archive.passwordFile"));

    assert!(local.type_text("C:\\fixture\\bundle.part1.rar"));
    let hits = render_archive(&mut local, false, &[]);
    assert!(hits.contains("archive.submit") && hits.contains("archive.passwordFile"));
    local.action("archive.passwordFile");
    assert!(local.visible());
    assert!(local.type_text("disk-secret"));
    assert_eq!(
        local.action("archive.submit"),
        Some((
            "archive.setPassword".into(),
            json!({"filePath":"C:\\fixture\\bundle.part1.rar","password":"disk-secret"})
        ))
    );
    local.reply("archive.actionResult", &json!({"ok":true}));

    local.action("archive.file:C:\\fixture\\bundle.part1.rar");
    assert_eq!(
        local.action("archive.submit"),
        Some((
            "archive.extract".into(),
            json!({"filePath":"C:\\fixture\\bundle.part1.rar"})
        ))
    );
    local.reply(
        "archive.extractResult",
        &json!({"ok":true,"sets":[{"id":"fast"}]}),
    );
    // Fast extraction finishes before the next snapshot arrives: ready notice opens output folder.
    local.update(&[json!({
        "id":"fast", "name":"bundle.part1.rar", "directory":"C:\\fixture",
        "destination":"C:\\fixture\\out", "jobIds":[], "state":"completed"
    })]);
    let hits = render_archive(&mut local, false, &[]);
    assert!(hits.contains("archive.output:fast") && hits.contains("archive.dismissReady"));
    local.action("archive.output:fast");
    assert_eq!(local.take_folder().as_deref(), Some("C:\\fixture\\out"));

    // 2. Remote server archive browser: browse subfolder, set advance password, extract, and remote ready notice.
    let mut remote = Archive::default();
    remote.configure(true, true);
    remote.update(&[]);
    assert_eq!(
        remote.action("archive.file"),
        Some((
            "folders.browse".into(),
            json!({"path":null,"files":"archives"})
        ))
    );
    remote.reply(
        "folders.browseResult",
        &json!({
            "ok":true,
            "path":"/srv",
            "folders":[{"name":"incoming","path":"/srv/incoming"}],
            "files":[]
        }),
    );
    let hits = render_archive(&mut remote, true, &[]);
    assert!(hits.contains("archive.row0") && !hits.contains("archive.submit"));
    assert_eq!(
        remote.action("archive.row0"),
        Some((
            "folders.browse".into(),
            json!({"path":"/srv/incoming","files":"archives"})
        ))
    );
    remote.reply(
        "folders.browseResult",
        &json!({
            "ok":true,
            "path":"/srv/incoming",
            "parent":"/srv",
            "folders":[],
            "files":[{"name":"release.zip","path":"/srv/incoming/release.zip"}]
        }),
    );
    render_archive(&mut remote, true, &[]);
    assert!(remote.action("archive.row0").is_none());
    let hits = render_archive(&mut remote, true, &[]);
    assert!(hits.contains("archive.submit") && hits.contains("archive.passwordFile"));
    remote.action("archive.passwordFile");
    assert!(remote.type_text("srv-pw"));
    assert_eq!(
        remote.action("archive.submit"),
        Some((
            "archive.setPassword".into(),
            json!({"filePath":"/srv/incoming/release.zip","password":"srv-pw"})
        ))
    );
    remote.reply("archive.actionResult", &json!({"ok":true}));

    remote.action("archive.file");
    remote.reply(
        "folders.browseResult",
        &json!({
            "ok":true,
            "path":"/srv/incoming",
            "parent":"/srv",
            "folders":[],
            "files":[{"name":"release.zip","path":"/srv/incoming/release.zip"}]
        }),
    );
    remote.action("archive.row0");
    assert_eq!(
        remote.action("archive.submit"),
        Some((
            "archive.extract".into(),
            json!({"filePath":"/srv/incoming/release.zip"})
        ))
    );
    remote.reply(
        "archive.extractResult",
        &json!({"ok":true,"sets":[{"id":"srv1"}]}),
    );
    remote.update(&[json!({
        "id":"srv1", "name":"release.zip", "directory":"/srv/incoming",
        "destination":"/srv/out", "jobIds":[], "state":"completed"
    })]);
    let hits = render_archive(&mut remote, true, &[]);
    assert!(hits.contains("archive.details:srv1") && !hits.contains("archive.output:srv1"));
    assert!(remote.take_folder().is_none());
}
