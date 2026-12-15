use inbound_desktop::intake::Intake;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::HashSet;

const MAGNET: &str = "magnet:?xt=urn:btih:847ade80641d57b5cd77da6640b90f14408aa7d8";
const LISTED: &str = "294cc5ba-4733-4ed1-99af-12dc2567c1c4";
const INSPECT: &str = "torrent.inspectResult";

fn open(input: &str) -> Intake {
    let mut sheet = Intake::default();
    sheet.set_torrent_account(true);
    let hello = json!({"hostKind":"windows","capabilities":["torrents","remote"]});
    let (kind, body) = sheet
        .open(
            "torrent-add",
            input,
            &json!({"torrentsEnabled":true}),
            &hello,
        )
        .unwrap();
    assert_eq!(kind, "torrent.inspect");
    assert_eq!(body["input"], input.lines().next().unwrap());
    sheet
}

fn controls(sheet: &mut Intake) -> HashSet<String> {
    let mut hits = HashSet::new();
    sheet.draw(
        &mut Painter::new(&mut Bitmap::new(1100, 950), &mut Gfx::new(), 1.),
        Rect::new(0., 0., 1100., 950.),
        true,
        &mut |_, id| {
            hits.insert(id.to_owned());
        },
    );
    hits
}

fn click(sheet: &mut Intake, id: &str) -> Option<(String, Value)> {
    let hits = controls(sheet);
    assert!(hits.contains(id), "missing {id}: {hits:?}");
    sheet.action(id)
}

#[test]
fn replaced_provider_read_cannot_reactivate_cached_files_on_the_local_route() {
    let mut s = open(MAGNET);
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    let (kind, body) = click(&mut s, "intake.route.0").unwrap();
    assert_eq!(kind, "remote.classify");
    assert_eq!(body["text"], MAGNET);
    s.track_request("old-provider");
    assert!(!controls(&mut s).contains("intake.add"));

    // Re-inspect the original input using the default local route.
    assert_eq!(s.action("intake.read").unwrap().0, "torrent.inspect");
    s.track_request("new-local");
    assert!(!s.current_request("old-provider"));
    s.reply(
        "remote.classifyResult",
        &json!({"ok":true,"kind":"magnet","cached":true,
        "files":[{"fileId":"old","relativePath":"old","size":42,"selectable":true}]}),
    );
    assert!(s.current_request("new-local"));
    assert!(!controls(&mut s).contains("intake.add"));
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    assert!(controls(&mut s).contains("intake.ask.0"));
    let (kind, add) = click(&mut s, "intake.add").unwrap();
    assert_eq!(kind, "torrent.add");
    assert_eq!(add["input"], MAGNET);
    assert_eq!(add["files"], "askWhenReady");
    assert!(add.get("fileIds").is_none() && add.get("approveUncached").is_none());
}

#[test]
fn duplicate_navigation_expires_on_route_change_and_returns_only_after_fresh_inspection() {
    let mut s = open(MAGNET);
    let duplicate = json!({"ok":true,"kind":"magnet","existingJobId":LISTED});
    let show = format!("intake.show.{LISTED}");
    s.reply(INSPECT, &duplicate);
    let hits = controls(&mut s);
    assert!(hits.contains(&show) && !hits.contains("intake.add"));
    assert_eq!(
        click(&mut s, "intake.route.0").unwrap().0,
        "remote.classify"
    );
    s.reply("remote.classifyResult", &json!({"ok":false}));
    let hits = controls(&mut s);
    assert!(!hits.contains(&show) && !hits.contains("intake.add"));
    s.action(&show);
    assert!(s.take_show_job().is_none() && s.visible());
    assert_eq!(
        click(&mut s, "intake.route.0").unwrap().0,
        "torrent.inspect"
    );
    s.reply(INSPECT, &duplicate);
    assert!(click(&mut s, &show).is_none());
    assert!(!s.visible());
    assert_eq!(s.take_show_job().as_deref(), Some(LISTED));
    assert!(s.take_show_job().is_none());
}

#[test]
fn only_a_confirmed_refusal_offers_retry_after_a_single_add() {
    for (kind, reply, retry) in [
        ("torrent.addResult", json!({"ok":false}), true),
        (
            "torrent.addResult",
            json!({"ok":true,"existing":true}),
            false,
        ),
        ("error", json!({"ok":false}), false),
    ] {
        let mut s = open(MAGNET);
        s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
        let first = click(&mut s, "intake.add").unwrap();
        assert!(!controls(&mut s).contains("intake.add"));
        s.reply(kind, &reply);
        assert_eq!(
            controls(&mut s).contains("intake.add"),
            retry,
            "{kind}: {reply}"
        );
        assert_eq!(s.action("intake.add"), retry.then_some(first));
    }
}

#[test]
fn select_all_in_mixed_batch_skips_failed_malformed_and_listed_inputs() {
    let mut s = open(&format!(
        "C:\\bad.torrent\nC:\\broken.torrent\nC:\\listed.torrent\n{MAGNET}"
    ));
    for (reply, next) in [
        (json!({"ok":false}), r"C:\broken.torrent"),
        (
            json!({"ok":true,"kind":"torrentFile","files":[{"index":5,"path":"a"},{"index":5,"path":"b"}]}),
            r"C:\listed.torrent",
        ),
        (
            json!({"ok":true,"kind":"torrentFile","existingJobId":LISTED}),
            MAGNET,
        ),
    ] {
        s.reply(INSPECT, &reply);
        let (kind, body) = s.action("intake.next").unwrap();
        assert_eq!(kind, "torrent.inspect");
        assert_eq!(body["input"], next);
    }
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    let hits = controls(&mut s);
    for i in 0..3 {
        assert!(!hits.contains(&format!("intake.group.{i}")));
    }
    assert!(hits.contains(&format!("intake.show.{LISTED}")));
    click(&mut s, "intake.none");
    assert!(!controls(&mut s).contains("intake.add"));
    click(&mut s, "intake.all");
    let (kind, add) = click(&mut s, "intake.add").unwrap();
    assert_eq!(kind, "torrent.add");
    assert_eq!(add["input"], MAGNET);
    s.reply("torrent.addResult", &json!({"ok":true,"accepted":true}));
    assert!(s.action("intake.next").is_none());
}
