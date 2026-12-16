use inbound_desktop::intake::Intake;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::HashMap;

const PATH: &str = r"C:\synthetic\links.dlc";
const PREVIEW: &str = "remote.container.previewResult";

struct Sheet {
    intake: Intake,
    bitmap: Bitmap,
    gfx: Gfx,
}

impl Sheet {
    fn new() -> Self {
        let mut intake = Intake::default();
        let hello = json!({"hostKind":"windows","capabilities":["remote"]});
        let request = intake
            .open("container-import", PATH, &json!({}), &hello)
            .unwrap();
        assert_eq!(
            request,
            ("remote.container.preview".into(), json!({"path":PATH}))
        );
        Self {
            intake,
            bitmap: Bitmap::new(900, 800),
            gfx: Gfx::new(),
        }
    }

    fn render(&mut self) -> HashMap<String, Rect> {
        let mut hits = HashMap::new();
        self.intake.draw(
            &mut Painter::new(&mut self.bitmap, &mut self.gfx, 1.),
            Rect::new(0., 0., 900., 800.),
            true,
            &mut |r, id| {
                hits.insert(id.to_owned(), r);
            },
        );
        hits
    }

    fn click(&mut self, id: &str) -> Option<(String, Value)> {
        assert!(self.render().contains_key(id), "missing target {id}");
        self.intake.action(id)
    }

    fn checkbox(&mut self) -> Vec<u8> {
        let r = self.render()["intake.group.0"];
        let y = r.cy() as usize;
        (y - 7..y + 8)
            .flat_map(|line| {
                let start = (line * 900 + r.x as usize) * 4;
                self.bitmap.pixels[start..start + 14 * 4].iter().copied()
            })
            .collect()
    }
}

#[test]
fn container_limit_remains_visible_when_account_is_missing() {
    let paint = |limited: bool| {
        let mut s = Sheet::new();
        s.intake.reply(
            PREVIEW,
            &json!({
                "ok":true,"linkLimitExceeded":limited,"accountProblem":"No account",
                "entries":[{"entryId":1,"displayName":"one.zip"}]
            }),
        );
        let hits = s.render();
        assert!(!hits.contains_key("intake.add"));
        let end = hits["intake.read"].y as usize * 900 * 4;
        s.bitmap.pixels[..end].to_vec()
    };
    assert!(paint(true) != paint(false));
}

#[test]
fn large_container_has_three_distinct_group_states_and_reachable_tail() {
    let mut s = Sheet::new();
    let entries: Vec<_> = (0..5005)
        .map(|i| {
            json!({
                "entryId":i+10,"packageIndex":1,"kind":"magnet","canAdd":i!=2
            })
        })
        .collect();
    s.intake.reply(
        PREVIEW,
        &json!({"ok":true,"previewId":"large",
        "packages":[{"index":1,"name":"Large"}],"entries":entries}),
    );
    let hits = s.render();
    assert!(!hits.contains_key("intake.row.0.2"));
    assert!(
        hits.keys()
            .filter(|id| id.starts_with("intake.row."))
            .count()
            < 12
    );
    let full = s.checkbox();
    s.click("intake.row.0.0");
    let mixed = s.checkbox();
    assert_ne!(mixed, full);
    s.click("intake.group.0");
    assert_eq!(s.checkbox(), full);
    s.click("intake.group.0");
    let empty = s.checkbox();
    assert!(empty != full && empty != mixed);
    assert!(!s.render().contains_key("intake.add"));
    s.click("intake.all");
    s.click("intake.last");
    assert!(!s.render().contains_key("intake.row.0.0"));
    s.click("intake.row.0.5004");
    s.click("intake.first");
    assert_eq!(s.checkbox(), mixed);
    let (kind, body) = s.click("intake.add").unwrap();
    assert_eq!(kind, "remote.container.add");
    assert_eq!(
        body["entryIds"],
        json!((10..5014).filter(|&i| i != 12).collect::<Vec<_>>())
    );
}

#[test]
fn failed_missing_account_and_expired_previews_require_a_fresh_read() {
    let mut s = Sheet::new();
    let entry = json!({"entryId":4,"kind":"magnet","canAdd":true});
    for reply in [
        json!({"ok":false}),
        json!({"ok":true,"previewId":"blocked","accountProblem":"Missing","entries":[entry]}),
        json!({"ok":true,"previewId":"expired","expiresAt":"2000-01-01T00:00:00Z","entries":[entry]}),
    ] {
        s.intake.reply(PREVIEW, &reply);
        let hits = s.render();
        assert!(!hits.contains_key("intake.add") && !hits.contains_key("intake.send"));
        assert_eq!(
            s.click("intake.read").unwrap(),
            ("remote.container.preview".into(), json!({"path":PATH}))
        );
    }
    s.intake.reply(
        PREVIEW,
        &json!({"ok":true,"previewId":"fresh","entries":[entry]}),
    );
    assert_eq!(s.click("intake.add").unwrap().1["previewId"], "fresh");
}

#[test]
fn unavailable_allows_retry_but_stop_and_timeout_retire_handoff() {
    for stop in [true, false] {
        let mut s = Sheet::new();
        s.intake
            .reply(PREVIEW, &json!({"ok":false,"canSendToJd":true}));
        let request = s.click("intake.send").unwrap();
        assert_eq!(
            request,
            ("remote.container.sendToJd".into(), json!({"path":PATH}))
        );
        s.intake.reply(
            "remote.container.sendResult",
            &json!({"ok":false,"status":"notRunning"}),
        );
        assert_eq!(s.click("intake.send").unwrap(), request);
        s.intake.track_request("retry");
        assert!(s.render().contains_key("intake.stop"));
        if stop {
            s.click("intake.stop");
        } else {
            s.intake.reply(
                "remote.container.sendResult",
                &json!({"ok":false,"status":"timedOut"}),
            );
        }
        assert!(!s.intake.current_request("retry"));
        s.intake.reply(
            "remote.container.sendResult",
            &json!({"ok":false,"status":"rejected"}),
        );
        let hits = s.render();
        for id in ["intake.send", "intake.read", "intake.stop"] {
            assert!(!hits.contains_key(id));
        }
        s.click("intake.cancel");
        assert!(!s.intake.visible());
    }
}
