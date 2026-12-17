use inbound_desktop::intake::Intake;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::HashMap;

const FILE: &str = r"C:\fixtures\links.ccf";
const READ: &str = "remote.container.preview";
const PREVIEW: &str = "remote.container.previewResult";
const SEND: &str = "remote.container.sendToJd";
const SENT: &str = "remote.container.sendResult";
const ADD: &str = "remote.container.add";
const ADDED: &str = "remote.container.addResult";

struct Sheet {
    intake: Intake,
    bitmap: Bitmap,
    gfx: Gfx,
    width: u32,
    height: u32,
}

impl Sheet {
    fn new(managed: bool, width: u32, height: u32) -> Self {
        let hello = json!({
            "hostKind":"windows","managed":managed,
            "serverName":"Fixture server","capabilities":["remote","uploads"]
        });
        Self::with_settings(&hello, &json!({}), width, height)
    }

    fn with_settings(hello: &Value, settings: &Value, width: u32, height: u32) -> Self {
        let mut intake = Intake::default();
        assert_eq!(
            intake.open("container-import", FILE, settings, hello),
            (hello["managed"] != true).then(|| (READ.into(), json!({"path":FILE})))
        );
        Self {
            intake,
            bitmap: Bitmap::new(width, height),
            gfx: Gfx::new(),
            width,
            height,
        }
    }

    fn render(&mut self) -> HashMap<String, Rect> {
        let mut hits = HashMap::new();
        self.intake.draw(
            &mut Painter::new(&mut self.bitmap, &mut self.gfx, 1.),
            Rect::new(0., 0., self.width as f32, self.height as f32),
            true,
            &mut |rect, id| {
                if id != "intake.cancel" {
                    assert!(hits.insert(id.to_owned(), rect).is_none(), "duplicate {id}");
                } else {
                    // The footer and window close button deliberately share this command.
                    hits.insert(id.to_owned(), rect);
                }
            },
        );
        hits
    }

    fn click(&mut self, id: &str) -> Option<(String, Value)> {
        assert!(self.render().contains_key(id), "no rendered action {id}");
        self.intake.action(id)
    }

    fn handoff_offer(&mut self) {
        self.intake.reply(
            PREVIEW,
            &json!({"ok":false,"notSupported":true,"canSendToJd":true}),
        );
    }
}

#[test]
fn managed_preview_and_each_handoff_require_a_distinct_rendered_confirmation() {
    let mut sheet = Sheet::new(true, 400, 540);
    assert!(!sheet.render().contains_key("intake.send"));
    assert_eq!(
        sheet.click("intake.confirm"),
        Some((READ.into(), json!({"path":FILE})))
    );
    sheet.handoff_offer();

    assert!(sheet.click("intake.send").is_none());
    assert!(sheet.click("intake.keep").is_none());
    assert!(sheet.intake.visible());
    assert!(!sheet.render().contains_key("intake.confirm"));
    for _ in 0..2 {
        assert!(sheet.click("intake.send").is_none());
        assert_eq!(
            sheet.click("intake.confirm"),
            Some((SEND.into(), json!({"path":FILE})))
        );
        sheet
            .intake
            .reply(SENT, &json!({"ok":false,"status":"rejected"}));
    }
}

#[test]
fn managed_confirmation_is_unavailable_if_disclosure_cannot_fit() {
    let mut sheet = Sheet::new(true, 400, 220);
    let hits = sheet.render();
    assert!(hits.contains_key("intake.cancel"));
    assert!(!hits.contains_key("intake.confirm"));
}

#[test]
fn invalid_handoff_is_terminal_and_close_retires_an_in_flight_send() {
    for close_while_waiting in [true, false] {
        let mut sheet = Sheet::new(false, 900, 800);
        sheet.handoff_offer();
        assert_eq!(
            sheet.click("intake.send"),
            Some((SEND.into(), json!({"path":FILE})))
        );
        sheet.intake.track_request("handoff");
        let waiting = sheet.render();
        assert!(waiting["intake.stop"].y < waiting["intake.cancel"].y);
        if close_while_waiting {
            sheet.click("intake.cancel");
            assert!(!sheet.intake.visible());
        } else {
            sheet
                .intake
                .reply(SENT, &json!({"ok":false,"status":"invalidInput"}));
            let hits = sheet.render();
            assert!(!hits.contains_key("intake.send") && !hits.contains_key("intake.stop"));
            assert!(hits.contains_key("intake.cancel"));
        }
        assert!(!sheet.intake.current_request("handoff"));
    }
}

#[test]
fn known_prewrite_failure_requires_reread_and_partial_result_cannot_be_resubmitted() {
    let mut sheet = Sheet::new(false, 900, 800);
    let mut preview = json!({
        "ok":true,"previewId":"first","entries":[
            {"entryId":4,"kind":"magnet","canAdd":true,"displayName":"First"},
            {"entryId":5,"kind":"magnet","canAdd":true,"displayName":"Second"}
        ]
    });
    sheet.intake.reply(PREVIEW, &preview);
    assert_eq!(sheet.click("intake.add").unwrap().0, ADD);
    sheet
        .intake
        .reply(ADDED, &json!({"ok":false,"outcomes":[]}));
    assert!(!sheet.render().contains_key("intake.add"));
    assert_eq!(sheet.click("intake.read").unwrap().0, READ);
    preview["previewId"] = json!("fresh");
    sheet.intake.reply(PREVIEW, &preview);
    let (_, body) = sheet.click("intake.add").unwrap();
    assert_eq!(body["previewId"], "fresh");
    assert_eq!(body["entryIds"], json!([4, 5]));
    sheet.intake.reply(
        ADDED,
        &json!({"ok":true,"jobsLeftOut":true,"outcomes":[
            {"entryId":4,"ok":true,"existing":true},
            {"entryId":5,"ok":false,"error":"Fixture destination is full."}
        ]}),
    );
    let hits = sheet.render();
    for id in [
        "intake.add",
        "intake.read",
        "intake.row.0.0",
        "intake.row.0.1",
    ] {
        assert!(!hits.contains_key(id), "retired action {id}");
    }
    assert!(hits.contains_key("intake.cancel"));
}

#[test]
fn host_preview_notes_are_painted_even_when_account_blocks_import() {
    let render = |note: &str| {
        let mut sheet = Sheet::new(false, 900, 800);
        sheet.intake.reply(
            PREVIEW,
            &json!({
                "ok":true,"problems":[note],"accountProblem":"Missing",
                "entries":[{"entryId":1,"displayName":"Fixture"}]
            }),
        );
        let hits = sheet.render();
        assert!(!hits.contains_key("intake.add"));
        let top = hits["intake.read"].y as usize * 900 * 4;
        sheet.bitmap.pixels[top..top + 19 * 900 * 4].to_vec()
    };
    assert_ne!(
        render("Some entries were unreadable."),
        render("The file contains warnings.")
    );
}

#[test]
fn a_long_entry_name_leaves_room_for_preview_and_add_refusal_reasons() {
    let paint =
        |reason: &str, add: bool| {
            let mut sheet = Sheet::new(false, 900, 800);
            sheet.intake.reply(PREVIEW, &json!({
            "ok":true,"previewId":"fixture","entries":[
                {"entryId":5,"kind":"magnet","canAdd":true,"displayName":"fixture-".repeat(32),
                 "reason":if add { "" } else { reason }}
            ]
        }));
            let row = sheet.render()["intake.row.0.0"];
            if add {
                assert_eq!(sheet.click("intake.add").unwrap().0, ADD);
                sheet.intake.reply(
                    ADDED,
                    &json!({"ok":false,"outcomes":[
                        {"entryId":5,"ok":false,"error":reason}
                    ]}),
                );
                sheet.render();
            }
            let y = row.y as usize;
            let width = sheet.width as usize;
            let pixels = &sheet.bitmap.pixels;
            (
                pixels[(y + 2) * width * 4..(y + 15) * width * 4].to_vec(),
                pixels[(y + 16) * width * 4..(y + 30) * width * 4].to_vec(),
            )
        };
    for add in [false, true] {
        let no_space = paint("Not enough free space.", add);
        let denied = paint("This folder is not writable.", add);
        assert_eq!(no_space.0, denied.0, "the filename line should stay put");
        assert_ne!(no_space.1, denied.1, "the refusal reason must be painted");
    }
}

fn destination_sheet(
    managed: bool,
    settings_capability: bool,
    default: &str,
    last: &str,
    chosen: &str,
) -> Sheet {
    let mut capabilities = vec!["remote", "uploads"];
    if settings_capability {
        capabilities.extend(["settings", "settingsCompareAndSwap"]);
    }
    let hello = json!({
        "hostKind":"windows","managed":managed,
        "serverName":"Fixture server","capabilities":capabilities
    });
    let settings = json!({
        "defaultDownloadDirectory":default,"lastDestinationDirectory":last,
        "favoriteFolders":[{"path":chosen,"name":"Fixture destination"}]
    });
    let mut sheet = Sheet::with_settings(&hello, &settings, 900, 800);
    if managed {
        assert_eq!(sheet.click("intake.confirm").unwrap().0, READ);
    }
    sheet.intake.reply(
        PREVIEW,
        &json!({"ok":true,"previewId":"draft","entries":[
            {"entryId":1,"kind":"magnet","canAdd":true},
            {"entryId":2,"kind":"magnet","canAdd":true}
        ]}),
    );
    sheet
}

#[test]
fn container_validates_destinations_in_the_selected_hosts_path_style() {
    for (managed, default, path, valid) in [
        (false, r"C:\Default", r"C:relative", false),
        (false, r"C:\Default", r"\\fixture\share\folder", true),
        (false, r"C:\Default", r"C:\", true),
        (true, r"D:\Default", r"\\fixture\share", false),
        (true, "/fixture", r"D:\Downloads", false),
        (true, "/fixture", "/", true),
        (true, "/fixture", "", true),
    ] {
        let mut sheet = destination_sheet(managed, false, default, "", path);
        if !path.is_empty() {
            sheet.click("intake.favorite");
        }
        assert_eq!(sheet.render().contains_key("intake.add"), valid, "{path:?}");
        let add = sheet.intake.action("intake.add");
        assert_eq!(add.is_some(), valid, "{path:?}");
        if let Some((kind, body)) = add {
            assert_eq!(kind, ADD);
            assert_eq!(
                body["destination"],
                json!((!path.is_empty()).then_some(path))
            );
        }
    }
}

#[test]
fn container_uses_last_folder_and_saves_confirmed_changes_against_fresh_settings() {
    let mut saved = destination_sheet(false, true, r"C:\Default", r"D:\Last", "");
    assert_eq!(
        saved.click("intake.add").unwrap().1["destination"],
        r"D:\Last"
    );

    let mut sheet = destination_sheet(false, true, r"C:\Default", r"D:\Last", r"E:\Chosen");
    sheet.click("intake.favorite");
    assert_eq!(
        sheet.click("intake.add").unwrap().1["destination"],
        r"E:\Chosen"
    );
    sheet.intake.reply(
        ADDED,
        &json!({"ok":true,"outcomes":[
            {"entryId":1,"ok":true},{"entryId":2,"ok":false}
        ]}),
    );
    assert_eq!(
        sheet.intake.action("intake.next"),
        Some(("settings.get".into(), json!({})))
    );
    assert!(sheet.intake.action("intake.next").is_none());
    let fresh = json!({"revision":9,"lastDestinationDirectory":r"D:\Other",
        "recentUrls":["fixture"],"defaultQueueId":7});
    sheet
        .intake
        .reply("settings.result", &json!({"ok":true,"settings":fresh}));
    let (kind, body) = sheet.intake.action("intake.next").unwrap();
    let mut expected = fresh;
    expected["lastDestinationDirectory"] = json!(r"E:\Chosen");
    assert_eq!(kind, "settings.update");
    assert_eq!(body, json!({"expectedRevision":9,"settings":expected}));
    sheet.intake.reply(
        "settings.result",
        &json!({"ok":false,"settings":{"revision":10}}),
    );
    assert!(
        sheet.intake.action("intake.next").is_none(),
        "do not retry a conflicted save"
    );
    assert!(!sheet.render().contains_key("intake.add"));
}

#[test]
fn container_saves_no_folder_for_blank_failed_unconfirmed_or_remote_adds() {
    let success = json!({"ok":true,"outcomes":[{"entryId":1,"ok":true}]});
    for (managed, capability, path, reply) in [
        (false, true, "", success.clone()),
        (false, true, r"D:\Chosen", Value::Null),
        (
            false,
            true,
            r"D:\Chosen",
            json!({"ok":false,"outcomes":[{"entryId":1,"ok":false},{"entryId":2,"ok":false}]}),
        ),
        (false, false, r"D:\Chosen", success.clone()),
        (true, true, r"D:\Chosen", success),
    ] {
        let mut sheet = destination_sheet(managed, capability, r"C:\Default", "", path);
        if !path.is_empty() {
            sheet.click("intake.favorite");
        }
        assert_eq!(sheet.click("intake.add").unwrap().0, ADD);
        sheet.intake.reply(ADDED, &reply);
        assert!(sheet.intake.action("intake.next").is_none());
    }
}
