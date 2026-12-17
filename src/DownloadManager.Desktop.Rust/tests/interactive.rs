//! Opt-in human checks for IME placement, monitor changes and Explorer drag.
//! The wrapper deliberately omits Desktop::start: no IPC or installed Host.
use inbound_desktop::{desktop::Desktop, ipc::Update};
use mdshared_ui::{
    a11y::{Tree, accesskit::NodeId},
    gfx::{Painter, Rect},
    host::{self, App, Cx, Event},
};
use serde_json::json;
use std::{fs, path::PathBuf};

use std::time::{Duration, Instant};
struct Probe(Desktop, bool, Option<Rect>);
impl App for Probe {
    type Message = Update;
    fn start(&mut self, cx: &mut Cx<'_, Update>) {
        if self.1 {
            cx.window().focus_window();
            self.0.command("add");
            cx.timer_at("probe-input", Instant::now() + Duration::from_millis(400));
        }
        eprintln!(
            "Isolated test window, scale {}. Ctrl+N opens Smart Add.",
            cx.scale()
        );
    }
    fn event(&mut self, cx: &mut Cx<'_, Update>, e: Event) {
        match &e {
            Event::Scale(s) => eprintln!("Scale changed to {s}"),
            Event::Preedit(Some(_)) => eprintln!("Composition in progress at scale {}", cx.scale()),
            Event::Text(_) => eprintln!("Text event at scale {}", cx.scale()),
            Event::Key(k) if self.1 => eprintln!(
                "Key event, text={}, focused={}",
                k.text.is_some(),
                cx.focused()
            ),
            _ => {}
        }
        self.0.event(cx, e);
    }
    fn draw(&mut self, cx: &mut Cx<'_, Update>, p: &mut Painter<'_>, r: Rect) {
        App::draw(&mut self.0, cx, p, r);
    }
    fn timer_fired(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        #[cfg(windows)]
        if name == "probe-input" && self.1 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let RawWindowHandle::Win32(window) = cx.window().window_handle().unwrap().as_raw()
            else {
                unreachable!()
            };
            #[link(name = "user32")]
            unsafe extern "system" {
                fn PostMessageW(hwnd: isize, message: u32, key: usize, data: isize) -> i32;
            }
            // Only this fixture HWND. No global input, clipboard, user profile or real Host.
            for (key, scan) in [(0x41, 0x1e), (0x42, 0x30), (0x43, 0x2e), (8, 14)] {
                for (message, flags) in [(0x100, 0), (0x102, 0), (0x101, 0xc0000000u32)] {
                    let value = if message == 0x102 && key != 8 {
                        key + 32
                    } else {
                        key
                    };
                    assert_ne!(
                        unsafe {
                            PostMessageW(
                                window.hwnd.get(),
                                message,
                                value,
                                (flags | (scan << 16) | 1) as isize,
                            )
                        },
                        0
                    );
                }
            }
            cx.timer_at("probe-check", Instant::now() + Duration::from_millis(600));
            return;
        }
        if name == "probe-check" && self.1 {
            if !(self.0.add_text_matches("ab") || self.0.add_text_matches("AB")) {
                eprintln!(
                    "Smart Add did not receive ABC followed by Backspace. focused={}",
                    cx.focused()
                );
                cx.exit();
                return;
            }
            eprintln!(
                "Smart Add: native key messages, text insertion and Backspace verified at scale {}",
                cx.scale()
            );
            self.2 = self.0.add_caret();
            let base = if self.0.add_text_matches("ab") {
                "ab"
            } else {
                "AB"
            };
            // Exercise the editor at the toolkit's IME boundary, without
            // installing a language pack or changing system keyboard state.
            for (s, commit) in [("仮", false), ("日本語", true), ("é", true)] {
                self.0.event(
                    cx,
                    Event::Preedit(mdshared_ui::textfield::Preedit::new(
                        s.to_owned(),
                        Some((s.len(), s.len())),
                    )),
                );
                self.0.event(cx, Event::Preedit(None));
                if commit {
                    self.0.event(cx, Event::Text(s.to_owned()));
                }
            }
            if !self.0.add_text_matches(&format!("{base}日本語é")) {
                eprintln!("IME cancellation or commit did not preserve the expected text");
                cx.exit();
                return;
            }
            cx.request_redraw_all();
            cx.timer_at("probe-caret", Instant::now() + Duration::from_millis(250));
            return;
        }
        if name == "probe-caret" && self.1 {
            if let (Some(before), Some(after)) = (self.2, self.0.add_caret()) {
                eprintln!(
                    "Toolkit IME cancel / CJK + accent commit: caret {} -> {} DIP, row {} -> {}",
                    before.x, after.x, before.y, after.y
                );
                VERIFIED.store(
                    after.x > before.x && after.y == before.y,
                    std::sync::atomic::Ordering::Release,
                );
            }
            cx.exit();
            return;
        }
        self.0.timer_fired(cx, name)
    }
    fn accessibility(&mut self, cx: &mut Cx<'_, Update>, tree: &mut Tree) -> NodeId {
        self.0.accessibility(cx, tree)
    }
}

static VERIFIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("Inbound-drag-test.txt"));
        let _ = fs::remove_dir(&self.0);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let automatic = std::env::args_os().any(|a| a == "--native-input");
    if !automatic && !std::env::args_os().any(|a| a == "--manual") {
        println!("interactive ... ignored (requires --manual)");
        return Ok(());
    }
    let dir = std::env::temp_dir().join(format!("inbound-qa-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir)?;
    let source = Fixture(dir);
    let path = source.0.join("Inbound-drag-test.txt");
    let contents = b"Inbound Explorer drag test\r\n";
    fs::write(&path, contents)?;
    let mut ui = Desktop::default();
    ui.dark = true;
    let id = uuid::Uuid::new_v4().to_string();
    ui.apply(Update::Ready{
        hello:json!({"hostKind":"windows","capabilities":["fileDrag"]}),
        snapshot:json!({"settings":{},"jobs":[{"id":id,"fileName":"Inbound-drag-test.txt","state":"completed",
            "totalBytes":contents.len(),"receivedBytes":contents.len(),"progress":1,"finalFilePath":path,
            "destinationDirectory":source.0,"url":"https://example.invalid/test"}]})
    });
    ui.select(&id);
    host::run(
        host::Config::new("Inbound · isolated input and drag check")
            .size(1050., 700.)
            .min_size(700., 560.)
            .dark(true),
        Probe(ui, automatic, None),
    )?;
    assert_eq!(fs::read(path)?, contents);
    assert!(!automatic || VERIFIED.load(std::sync::atomic::Ordering::Acquire));
    Ok(())
}
