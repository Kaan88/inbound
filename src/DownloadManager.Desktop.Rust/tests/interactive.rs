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

struct Probe(Desktop);
impl App for Probe {
    type Message = Update;
    fn start(&mut self, cx: &mut Cx<'_, Update>) {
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
            _ => {}
        }
        self.0.event(cx, e);
    }
    fn draw(&mut self, cx: &mut Cx<'_, Update>, p: &mut Painter<'_>, r: Rect) {
        App::draw(&mut self.0, cx, p, r);
    }
    fn timer_fired(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        self.0.timer_fired(cx, name)
    }
    fn accessibility(&mut self, cx: &mut Cx<'_, Update>, tree: &mut Tree) -> NodeId {
        self.0.accessibility(cx, tree)
    }
}

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("Inbound-drag-test.txt"));
        let _ = fs::remove_dir(&self.0);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !std::env::args_os().any(|a| a == "--manual") {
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
        Probe(ui),
    )?;
    assert_eq!(fs::read(path)?, contents);
    Ok(())
}
