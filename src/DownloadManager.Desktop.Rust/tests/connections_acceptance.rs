#![cfg(windows)]

use inbound_desktop::inspector::{Inspector, draw};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::json;

#[test]
fn request_state_and_exact_bytes_repaint_independently_of_speed_and_progress() {
    for width in [420, 780] {
        let mut gfx = Gfx::new();
        let mut inspector = Inspector::default();
        inspector.tab = 1;
        // No total: the progress cell stays indeterminate. A one-byte change
        // above 1 MiB cannot change the rounded Downloaded column either.
        let mut render = |state: &str, bytes: u64, hover: bool| {
            inspector.connections = json!([{
                "state":state, "receivedBytes":bytes, "bytesPerSecond":0, "rangeStart":1024
            }]);
            inspector.pointer = None;
            let mut bitmap = Bitmap::new(width, 550);
            for _ in 0..=usize::from(hover) {
                let mut row = None;
                draw(
                    &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                    Rect::new(0., 46., width as f32, 504.),
                    &mut inspector,
                    &json!({"state":"downloading","activeConnections":1}),
                    true,
                    &mut |r, id| {
                        if id == "list:connection:0" {
                            row = Some(r);
                        }
                    },
                );
                let row = row.expect("hover target for the current request");
                inspector.pointer = Some((row.cx(), row.cy()));
            }
            bitmap.pixels
        };
        let states = ["Connecting", "Open", "Reading", "End of stream"];
        for pair in states.windows(2) {
            assert!(
                render(pair[0], 0, width == 420) != render(pair[1], 0, width == 420),
                "state transition {pair:?} invisible at {width}"
            );
        }
        let n = 1 << 20;
        assert!(render("Reading", n, false) == render("Reading", n + 1, false));
        assert!(render("Reading", n, true) != render("Reading", n + 1, true));
    }
}
