//! Rail artwork on the toolkit's 16 DIP grid. Half-unit centers keep the
//! straight strokes aligned at 100%; Painter caches masks at each scale.
use super::{Rgb, Shell};

const FILE: &str = "M4.5 1.5h4.8l3.2 3.2v8.8q0 1-1 1h-7q-1 0-1-1v-11q0-1 1-1zM9 1.5v4h3.5";
const FOLDER: &str = "M1.5 13V3.5q0-1 1-1h4l2 2h5q1 0 1 1V13q0 1-1 1h-11q-1 0-1-1zM1.5 5.5h5l1-1";
const MUSIC: &str = "M5.5 12.5V4l8-2.5V10M5.5 7l8-2.5M5.5 12.5a2 1.5 0 1 1-4 0a2 1.5 0 1 1 4 0M13.5 10a2 1.5 0 1 1-4 0a2 1.5 0 1 1 4 0";
const PROGRAM: &str = "M5 2.5h6q3 0 3 3v5q0 3-3 3H5q-3 0-3-3v-5q0-3 3-3zM2 5.5h12M6.5 8h-1a1.5 1.5 0 0 0 0 3h1M8 8.5v.2M8 11v.2M10 8l1.5 3";
const VIDEO: &str =
    "M3.5 3h6q1.5 0 1.5 1.5v7Q11 13 9.5 13h-6Q2 13 2 11.5v-7Q2 3 3.5 3zM11 7l3.5-2.5v7L11 9";
const HISTORY: &str = "M2 2v4h4M2 6a6.2 6.2 0 1 1-.1 4M7.5 4.5v4H11";
const SYNC: &str = "M2 6a6.3 6.3 0 0 1 12-.5M14 2v4h-3.5M14 10a6.3 6.3 0 0 1-12 .5M2 14v-4h3.5";
const CLOCK: &str = "M13.5 8a5.5 5.5 0 1 1-11 0a5.5 5.5 0 1 1 11 0M7.5 4.5V8h3";
const FAILED: &str = "M13.5 8a5.5 5.5 0 1 1-11 0a5.5 5.5 0 1 1 11 0M8 5v3.5M8 11v.2";
const CHECK: &str = "M3 8l3 3 7-7";
const SWARM: &str = "M10 8a2 2 0 1 1-4 0a2 2 0 1 1 4 0M6.5 6.5L4 4M9.5 6.5l2.5-2M10 9l2 1M7.5 10l-.5 2M6 8.5l-2 .5M4.5 3a1.2 1.2 0 1 1-2.4 0a1.2 1.2 0 1 1 2.4 0M14 4a1.2 1.2 0 1 1-2.4 0a1.2 1.2 0 1 1 2.4 0M14.5 10.5a1.2 1.2 0 1 1-2.4 0a1.2 1.2 0 1 1 2.4 0M8 13a1.2 1.2 0 1 1-2.4 0a1.2 1.2 0 1 1 2.4 0M4 9.5a1.2 1.2 0 1 1-2.4 0a1.2 1.2 0 1 1 2.4 0";
const DOWN: &str = "M7.5 1.5v11M3.5 8.5l4 4 4-4M3 14.5h9";
const UP: &str = "M7.5 14.5v-11M3.5 7.5l4-4 4 4M3 1.5h9";
const PAUSE: &str =
    "M2.5 4a1.5 1.5 0 0 1 3 0v8a1.5 1.5 0 0 1-3 0zM10.5 4a1.5 1.5 0 0 1 3 0v8a1.5 1.5 0 0 1-3 0z";
const ZIP: &str =
    "M9 13.5H2.5q-1 0-1-1v-9q0-1 1-1h4l2 2H14M1.5 5.5h5l1-1M11 5v1h2v2h-2v2h2v2h-2v1.5h3V12";
const LOCK: &str = "M4.5 7V5a3.5 3.5 0 0 1 7 0v2M3 7h10v7H3zM8 10v1.5";
const LIST: &str = "M2 4.5h.5M2 8h.5M2 11.5h.5M5 4.5h9M5 8h9M5 11.5h9";
const CLOUD: &str = "M4 12.5a2.8 2.8 0 1 1 .5-5.6a3.5 3.5 0 0 1 7 0a2.8 2.8 0 1 1 .5 5.6z";
const STORAGE: &str = "M3 13H1.5V3.5q0-1 1-1H6l2 2h5q1 0 1 1V7M1.5 5.5H6l1-1M4 10.5L5.5 8H13l1.5 2.5v3H4zM4 10.5h10M6 12h.5";
const GLOBE: &str = "M14 8a6 6 0 1 1-12 0a6 6 0 1 1 12 0M2 8h12M8 2q-5 6 0 12q5-6 0-12";
const TRANSFER: &str = "M2 5.5h12l-3.5-3.5M14 10.5H2l3.5 3.5";

pub(super) fn icon(s: &Shell<'_>, id: &str) -> (&'static str, Rgb) {
    let gray = s.color(0xa8a8a8, 0x575757);
    let blue = s.color(0x68b3f6, 0x1264ad);
    let green = s.color(0x80cf85, 0x227337);
    let amber = s.color(0xffb64c, 0x925600);
    let red = s.color(0xf57b78, 0xb3261e);
    let purple = s.color(0xba9cdb, 0x7543a2);
    let (path, color) = match id {
        "all" => (FOLDER, gray),
        "cat:Compressed" => (FILE, amber),
        "cat:Documents" => (FILE, blue),
        "cat:Music" => (MUSIC, purple),
        "cat:Programs" => (PROGRAM, green),
        "cat:Video" => (VIDEO, red),
        "unf" => (HISTORY, gray),
        "unf:active" | "tor:active" => (SYNC, blue),
        "unf:queued" | "tor:stalled" => (CLOCK, amber),
        "unf:failed" | "tor:errored" => (FAILED, red),
        "completed" | "tor:completed" => (CHECK, green),
        "tor" => (SWARM, purple),
        "tor:downloading" | "fromTB" => (DOWN, blue),
        "tor:seeding" => (UP, green),
        "tor:stopped" => (PAUSE, amber),
        "tor:checking" => (SYNC, purple),
        "tor:files" => (FOLDER, amber),
        "extractions" => (ZIP, blue),
        "pwd" => (LOCK, amber),
        "torbox" => (STORAGE, blue),
        "waitTB" => (CLOUD, blue),
        "sites-home" => (GLOBE, blue),
        "sites-transfers" => (TRANSFER, blue),
        "queues" => (LIST, gray),
        _ if id.starts_with("queue:") => (CLOCK, amber),
        _ => (FILE, gray),
    };
    (path, s.contrast.map_or(color, |hc| hc.window_text))
}
