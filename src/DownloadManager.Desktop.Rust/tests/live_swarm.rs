//! Opt-in Windows UI/Host/worker check; run tools/test-rust-live-swarm.ps1.
#![cfg(all(windows, not(test)))]

use inbound_desktop::{
    desktop::Desktop,
    ipc::{Client, Update, local_pipe},
};
use mdshared_text::Bitmap;
use mdshared_ui::{
    a11y::{Tree, accesskit::NodeId, id},
    gfx::{Gfx, Painter, Rect},
    host::{self, App, Cx, Event},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

const TICK: &str = "live-swarm-probe";

enum Ui {
    Open(String),
    Click(String, Sender<bool>),
    Frame(PathBuf),
    Exit,
}

struct Probe {
    desktop: Desktop,
    commands: Receiver<Ui>,
}

impl App for Probe {
    type Message = Update;

    fn start(&mut self, cx: &mut Cx<'_, Update>) {
        App::start(&mut self.desktop, cx);
        cx.timer_at(TICK, Instant::now() + Duration::from_millis(50));
    }

    fn timer_fired(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        if name != TICK {
            self.desktop.timer_fired(cx, name);
            return;
        }
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Ui::Open(magnet) => {
                    assert_eq!(inbound_desktop::intake::route(&magnet), Some("torrent-add"));
                    println!("UI opening torrent intake");
                    self.desktop.intake("torrent-add", &magnet);
                }
                Ui::Click(key, answer) => {
                    // Resolve the target against the mounted Desktop's rendered controls.
                    // Dispatch through Desktop's command handler without OS/UI input.
                    let mut tree = Tree::new(id("probe"));
                    tree.begin();
                    let focus = self.desktop.accessibility(cx, &mut tree);
                    tree.end(focus);
                    let found = tree.accepts(id(&key));
                    if found {
                        self.desktop.command(&key);
                        println!("UI {key}");
                    }
                    let _ = answer.send(found);
                }
                Ui::Frame(path) => self.frame(&path),
                Ui::Exit => {
                    cx.exit();
                    return;
                }
            }
            cx.request_redraw_all();
        }
        cx.timer_at(TICK, Instant::now() + Duration::from_millis(50));
    }

    fn draw(&mut self, cx: &mut Cx<'_, Update>, p: &mut Painter<'_>, damage: Rect) {
        App::draw(&mut self.desktop, cx, p, damage);
    }

    fn event(&mut self, cx: &mut Cx<'_, Update>, event: Event) {
        if matches!(
            event,
            Event::Resize { .. } | Event::Scale(_) | Event::Theme { .. }
        ) {
            self.desktop.event(cx, event);
        }
    }

    fn message(&mut self, cx: &mut Cx<'_, Update>, message: Update) {
        if let Update::Scoped(_, update) = &message
            && let Update::Reply(reply) = update.as_ref()
            && let Some(kind) = reply["type"].as_str()
            && kind.starts_with("torrent.")
        {
            // Keep the actual replies from the UI connection: the observer
            // separately checks persisted state and never edits the job.
            if !matches!(
                kind,
                "torrent.filesResult" | "torrent.piecesResult" | "torrent.peersResult"
            ) || reply["payload"]["running"] == true
                || kind == "torrent.filesResult"
            {
                println!("UI reply {}", reply);
            }
        }
        self.desktop.message(cx, message);
    }

    fn accessibility(&mut self, cx: &mut Cx<'_, Update>, tree: &mut Tree) -> NodeId {
        self.desktop.accessibility(cx, tree)
    }
}

impl Probe {
    fn frame(&mut self, path: &Path) {
        let (width, height) = (1520, 900);
        let mut bitmap = Bitmap::new(width, height);
        self.desktop.draw(
            &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
            Rect::new(0., 0., width as f32, height as f32),
        );
        for pixel in bitmap.pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let mut png = png::Encoder::new(fs::File::create(path).unwrap(), width, height);
        png.set_color(png::ColorType::Rgba);
        png.write_header()
            .unwrap()
            .write_image_data(&bitmap.pixels)
            .unwrap();
    }
}

struct Observer {
    client: Client,
    updates: Receiver<Update>,
    connected: bool,
    job: Value,
}

impl Observer {
    fn new() -> Self {
        let (send, updates) = mpsc::channel();
        let client = Client::connect(local_pipe().expect("isolated pipe"), move |update| {
            let _ = send.send(update);
        });
        Self {
            client,
            updates,
            connected: false,
            job: Value::Null,
        }
    }

    fn receive(&mut self) -> Option<Value> {
        match self.updates.recv_timeout(Duration::from_millis(200)) {
            Ok(Update::Ready { hello, snapshot }) => {
                assert!(
                    hello["capabilities"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|c| c == "torrents")
                );
                assert_eq!(snapshot["settings"]["torrentsEnabled"], true);
                self.connected = true;
            }
            Ok(Update::Events(events)) => {
                for event in events {
                    let job = &event["payload"]["job"];
                    if event["type"] == "job.event" && job["torrent"].is_object() {
                        if self.job["state"] != job["state"]
                            || self.job["torrent"]["awaitingFileChoice"]
                                != job["torrent"]["awaitingFileChoice"]
                            || self.job["torrent"]["seeding"] != job["torrent"]["seeding"]
                            || self.job["torrent"]["repairing"] != job["torrent"]["repairing"]
                        {
                            println!("Host event {event}");
                        }
                        self.job = job.clone();
                    }
                }
            }
            Ok(Update::Retire(ack)) => {
                let _ = ack.send(());
            }
            Ok(Update::Reply(reply)) => return Some(reply),
            _ => {}
        }
        None
    }

    fn wait(&mut self, why: &str, max: u64, condition: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(max);
        while !condition(self) {
            assert!(Instant::now() < deadline, "{why}: last job {}", self.job);
            self.receive();
            assert_ne!(self.job["state"], "failed", "{why}: {}", self.job);
        }
        println!("verified {why}");
    }

    fn request(&mut self, kind: &str, body: Value) -> Value {
        let request = self
            .client
            .send(kind, body, false)
            .expect("observer connection");
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            assert!(Instant::now() < deadline, "{kind} response timeout");
            if let Some(reply) = self.receive()
                && reply["replyTo"] == request
            {
                assert_eq!(reply["payload"]["ok"], true, "{kind}: {reply}");
                return reply["payload"].clone();
            }
        }
    }
}

fn click_if_rendered(ui: &Sender<Ui>, key: &str) -> bool {
    let (send, answer) = mpsc::channel();
    ui.send(Ui::Click(key.into(), send)).unwrap();
    answer
        .recv_timeout(Duration::from_secs(2))
        .expect("UI alive")
}

fn click(ui: &Sender<Ui>, key: &str) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if click_if_rendered(ui, key) {
            return;
        }
        assert!(Instant::now() < deadline, "control never rendered: {key}");
        thread::sleep(Duration::from_millis(125));
    }
}

fn wait_for_files(observer: &mut Observer, job: &Value, expected: &[(usize, &str)]) {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let response = observer.request("torrent.files", job.clone());
        let rows = response["files"].as_array().unwrap();
        if expected.iter().all(|(index, level)| {
            rows.iter().any(|row| {
                row["index"] == *index
                    && row["priority"] == *level
                    && row["wanted"] == (*level != "skip")
            })
        }) {
            println!("verified file priorities {response}");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "expected {expected:?}; got {response}"
        );
        thread::sleep(Duration::from_millis(125));
    }
}

fn digest(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut read = fs::File::open(path)?;
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let bytes = read.read(&mut buffer)?;
        if bytes == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buffer[..bytes]);
    }
}

fn exercise(run: &Path, ui: &Sender<Ui>) {
    let mut observer = Observer::new();
    observer.wait("connected to isolated Host", 20, |o| o.connected);
    let deadline = Instant::now() + Duration::from_secs(20);
    let magnet = loop {
        if let Ok(magnets) = fs::read_to_string(run.join("seed/out/magnets.txt"))
            && let Some(magnet) = magnets.lines().next()
        {
            break magnet.to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "seed fixture did not write its magnets"
        );
        thread::sleep(Duration::from_millis(125));
    };
    assert!(magnet.starts_with("magnet:?xt=urn:btih:"));
    assert!(!magnet.contains("&tr="));
    let seed_port: u16 = fs::read_to_string(run.join("seed-port.txt"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(seed_port > 0);
    // Connect observer first, then give Desktop's independent subscription a
    // moment to process its initial snapshot before submitting the magnet.
    thread::sleep(Duration::from_secs(2));
    ui.send(Ui::Open(format!("{magnet}&x.pe=127.0.0.1:{seed_port}")))
        .unwrap();
    thread::sleep(Duration::from_millis(1200));
    ui.send(Ui::Frame(run.join("00-intake.png"))).unwrap();
    click(ui, "intake.add");
    observer.wait(
        "magnet obtained metadata and is waiting on file choice",
        35,
        |o| {
            o.job["torrent"]["hasMetadata"] == true
                && o.job["torrent"]["awaitingFileChoice"] == true
        },
    );
    let job = json!({"jobId":observer.job["id"]});
    let job_id = observer.job["id"].as_str().unwrap().to_owned();
    let frame = |name: &str| ui.send(Ui::Frame(run.join(format!("{name}.png")))).unwrap();

    click(ui, "intake.cancel");
    click(ui, &format!("row:{job_id}"));
    click(ui, "inspector.tab:1");
    click(ui, "inspector.priority:0");
    frame("01-waiting-priority-menu");
    click(ui, "inspector.priority.high:0");
    click(ui, "inspector.priority:1");
    click(ui, "inspector.priority.low:1");
    click(ui, "inspector.priority:5");
    click(ui, "inspector.priority.skip:5");
    click(ui, "inspector.startFiles");
    observer.wait("selected files started", 15, |o| {
        o.job["torrent"]["awaitingFileChoice"] == false && o.job["state"] == "downloading"
    });
    wait_for_files(&mut observer, &job, &[(0, "high"), (1, "low"), (5, "skip")]);

    click(ui, "inspector.tab:2");
    observer.wait("positive transfer from the real peer", 65, |o| {
        o.job["receivedBytes"].as_u64().unwrap_or_default() > 1024 * 1024
    });
    let peers = observer.request("torrent.peers", job.clone());
    assert_eq!(peers["running"], true);
    let rows = peers["peers"].as_array().unwrap();
    assert!(
        !rows.is_empty() && rows.iter().all(|p| p["address"] == "127.0.0.1"),
        "{peers}"
    );
    println!("verified loopback peers {peers}");
    thread::sleep(Duration::from_millis(1200));
    frame("02-live-peers");

    click(ui, "inspector.tab:4");
    let pieces = observer.request("torrent.pieces", job.clone());
    assert!(pieces["have"].as_u64().unwrap_or_default() > 0, "{pieces}");
    assert!(
        pieces["have"].as_u64() < pieces["count"].as_u64(),
        "{pieces}"
    );
    println!("verified partial pieces {pieces}");
    thread::sleep(Duration::from_millis(1200));
    frame("03-live-pieces");
    click(ui, "inspector.tab:3");
    let trackers = observer.request("torrent.trackers", job.clone());
    assert_eq!(trackers["trackers"], json!([]), "{trackers}");
    click_if_rendered(ui, "inspector.announce");
    thread::sleep(Duration::from_millis(400));
    frame("04-trackerless-announce");

    click(ui, "inspector.tab:0");
    click(ui, "inspector.stop");
    observer.wait("paused from Inspector", 12, |o| o.job["state"] == "paused");
    click(ui, "inspector.tab:1");
    click(ui, "inspector.priority:1");
    click(ui, "inspector.priority.skip:1");
    wait_for_files(
        &mut observer,
        &job,
        &[(0, "high"), (1, "skip"), (5, "skip")],
    );
    frame("05-paused-priority-edits");

    click(ui, "inspector.tab:5");
    click(ui, "inspector.sequential");
    click(ui, "inspector.apply");
    observer.wait("sequential option committed", 10, |o| {
        o.job["torrent"]["sequential"] == true
    });
    frame("06-sequential");
    click(ui, "inspector.tab:0");
    click(ui, "inspector.resume");
    observer.wait("resumed from Inspector", 12, |o| {
        o.job["state"] == "downloading"
    });
    observer.wait("finished from isolated swarm", 160, |o| {
        o.job["state"] == "completed"
    });
    frame("07-completed");
    println!(
        "completion accounting: totalBytes={} receivedBytes={} wantedBytes={}",
        observer.job["totalBytes"],
        observer.job["receivedBytes"],
        observer.job["torrent"]["wantedBytes"]
    );
    for key in ["totalBytes", "receivedBytes"] {
        assert_eq!(
            observer.job[key], observer.job["torrent"]["wantedBytes"],
            "{key}"
        );
    }
    let download = run.join("download/Inbound T1 test pack");

    for (path, wanted) in [
        ("video/film.mkv", true),
        ("video/extras/making-of.mkv", false),
        ("subs/en.srt", true),
        ("subs/tr.srt", true),
        ("cover.jpg", true),
        ("readme.txt", false),
    ] {
        let dest = download.join(path);
        if wanted {
            let seed = run.join("seed/Inbound T1 test pack").join(path);
            let hash = digest(&dest).unwrap_or_else(|e| panic!("{}: {e}", dest.display()));
            assert_eq!(hash, digest(&seed).unwrap(), "{path}");
            println!(
                "verified SHA-256 {hash} {} bytes {path}",
                dest.metadata().unwrap().len()
            );
        } else {
            assert!(!dest.exists(), "skipped file finalized: {}", dest.display());
            println!("verified skipped file absent {path}");
        }
    }
    let skipped_parts: Vec<_> = fs::read_dir(download.join("video/extras"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with("making-of.mkv.") && name.ends_with(".part"))
        })
        .collect();
    let mut skipped_file_downloaded = false;
    for path in &skipped_parts {
        let hash = digest(path).unwrap();
        let source =
            digest(&run.join("seed/Inbound T1 test pack/video/extras/making-of.mkv")).unwrap();
        skipped_file_downloaded |= hash == source;
        println!(
            "observed skipped .part: {} bytes, SHA-256 {hash}, matches complete seed file: {}; {}",
            path.metadata().unwrap().len(),
            hash == source,
            path.display()
        );
    }

    click(ui, "inspector.startSeeding");
    observer.wait("completed job started seeding", 15, |o| {
        o.job["torrent"]["seeding"] == true
    });
    let seed = observer.request("torrent.pieces", job.clone());
    println!("seeding pieces: {seed}");
    frame("08-seeding");
    click(ui, "inspector.stopSeeding");
    observer.wait("completed job stopped seeding", 15, |o| {
        o.job["torrent"]["seeding"] == false
    });
    if env::var("SOL_SWARM_RECHECK").as_deref() == Ok("1") {
        recheck(run, ui, &mut observer, &job);
    }
    // Some pieces arrived while the file was wanted. Its .part can remain
    // sparse at full logical length; the full seed hash proves a bad transfer.
    assert!(
        !skipped_file_downloaded,
        "Skip did not prevent transfer: the skipped file was downloaded in full"
    );
}

fn recheck(run: &Path, ui: &Sender<Ui>, observer: &mut Observer, job: &Value) {
    click(ui, "inspector.tab:4");
    click(ui, "inspector.recheck");
    observer.wait("completed job entered recheck/repair", 12, |o| {
        o.job["torrent"]["repairing"] == true
    });
    ui.send(Ui::Frame(run.join("09-rechecking.png"))).unwrap();
    let peers = observer.request("torrent.peers", job.clone());
    println!("peers at recheck: {peers}");
    observer.wait("recheck settled", 45, |o| {
        o.job["torrent"]["repairing"] == false
    });
    assert_eq!(observer.job["state"], "completed");
    assert!(
        !observer.job["statusNote"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Repair stopped:")
    );
    ui.send(Ui::Frame(run.join("10-rechecked.png"))).unwrap();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(run) = env::var_os("SOL_SWARM_RUN").map(PathBuf::from) else {
        // Cargo's normal test harness compiles but does not execute this probe.
        return Ok(());
    };
    let data = env::var_os("DOWNLOADMANAGER_DATA").map(PathBuf::from);
    assert_eq!(data, Some(run.join("data")));
    assert!(env::var("DOWNLOADMANAGER_INSTANCE")?.starts_with("sol-swarm-"));
    let (ui, commands) = mpsc::channel();
    let driver = thread::spawn(move || {
        let result = std::panic::catch_unwind(|| exercise(&run, &ui));
        let _ = ui.send(Ui::Exit);
        result
    });
    let mut desktop = Desktop::default();
    desktop.dark = true;
    host::run(
        host::Config::new("Inbound — isolated live swarm check")
            .size(1520., 900.)
            .background(true),
        Probe { desktop, commands },
    )?;
    if let Err(failed) = driver.join().expect("driver thread") {
        std::panic::resume_unwind(failed);
    }
    println!("PASS: isolated Rust UI/Host/worker swarm");
    Ok(())
}
