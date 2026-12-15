#![cfg(windows)]

use inbound_desktop::{desktop::Desktop, ipc::Update};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::{
    fs,
    io::BufWriter,
    path::Path,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentThread, GetThreadTimes},
};

const BOUNDS: Rect = Rect::new(0., 0., 1600., 1000.);
const MB: f64 = 1048576.;
const GB: f64 = 1024. * MB;

struct Canvas {
    gfx: Gfx,
    bitmap: Bitmap,
    scale: f32,
}

impl Canvas {
    fn new(scale: f32) -> Self {
        Self {
            gfx: Gfx::new(),
            bitmap: Bitmap::new((BOUNDS.w * scale) as u32, (BOUNDS.h * scale) as u32),
            scale,
        }
    }

    fn draw(&mut self, ui: &mut Desktop) {
        ui.draw(
            &mut Painter::new(&mut self.bitmap, &mut self.gfx, self.scale),
            BOUNDS,
        );
    }

    fn save(&self, scene: &str) {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/desktop-parity/native");
        fs::create_dir_all(&dir).unwrap();
        let out = BufWriter::new(fs::File::create(dir.join(format!("{scene}.png"))).unwrap());
        let mut encoder = png::Encoder::new(out, self.bitmap.width, self.bitmap.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let rgb: Vec<u8> = self
            .bitmap
            .pixels
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgb).unwrap();
        writer.finish().unwrap();
    }
}

fn job(
    index: usize,
    name: &str,
    size: f64,
    state: &str,
    fraction: f64,
    rate: f64,
    description: &str,
) -> Value {
    let active = state == "downloading";
    json!({
        "id": format!("00000000-0000-4000-8000-{index:012}"),
        "fileName": name, "url": format!("https://example.org/{name}"),
        "destinationDirectory": r"C:\Users\me\Downloads", "description": description,
        "totalBytes": size.round() as u64, "receivedBytes": (size * fraction).round() as u64,
        "progress": fraction, "state": state, "bytesPerSecond": rate * MB,
        "isQueued": state == "queued", "canPause": active, "canResume": state == "paused",
        "resumeSupported": true, "requestedConnections": 8, "activeConnections": if active {8} else {0},
    })
}

// Main HTTP scene's local jobs. The two waiting TorBox records are not JobDtos.
fn main_jobs() -> Vec<Value> {
    let mut jobs = vec![
        job(
            1,
            "tears-of-steel-4k-blender-foundation",
            18.4 * GB,
            "downloading",
            0.30,
            12.4,
            "Torrent · 9 files · Ratio 0.00",
        ),
        job(
            2,
            "enwiki-20261201-pages-articles-multistream.xml.bz2",
            22.4 * GB,
            "downloading",
            0.025,
            113.6,
            "dumps.wikimedia.org · 8 of 8 connections",
        ),
        job(
            3,
            "ubuntu-25.10-desktop-amd64.iso",
            6.12 * GB,
            "completed",
            1.,
            0.,
            "Seeding to 2.00 · 1h 14m",
        ),
        job(
            4,
            "NASA_Apollo_Imagery_Archive (2 files)",
            9.6 * GB,
            "downloading",
            0.52,
            34.2,
            "Multi-part RAR · archive.org · auto-extract queued",
        ),
        job(
            5,
            "cuda_13.1.0_windows.exe",
            3.92 * GB,
            "failed",
            0.54,
            0.,
            "Signed URL expired after 2h",
        ),
        job(
            6,
            "census-microdata-2025-protected.zip",
            15.7 * MB,
            "completed",
            1.,
            0.,
            "Encrypted archive",
        ),
        job(
            7,
            "servo-nightly-windows-x64.zip",
            83.4 * MB,
            "completed",
            1.,
            0.,
            "Not extracted yet",
        ),
        job(
            8,
            "Python-3.13-Reference-Manual.pdf",
            4.1 * MB,
            "completed",
            1.,
            0.,
            "docs.python.org",
        ),
        job(
            9,
            "Musopen_Chopin_Nocturnes_FLAC.zip",
            312. * MB,
            "completed",
            1.,
            0.,
            "archive.org · public domain",
        ),
        job(
            10,
            "big_buck_bunny_1080p_h264.mov",
            263. * MB,
            "completed",
            1.,
            0.,
            "Blender Foundation open movie",
        ),
        job(
            11,
            "Sintel_2010_4K.mp4",
            1.42 * GB,
            "queued",
            0.,
            0.,
            "Night queue · starts at 01:00",
        ),
        job(
            12,
            "open-images-v7-validation.tar.gz",
            12.6 * GB,
            "queued",
            0.,
            0.,
            "Night queue · starts at 01:00",
        ),
        job(
            13,
            "debian-13.2.0-amd64-netinst.iso",
            784. * MB,
            "paused",
            0.62,
            0.,
            "Torrent · stopped by you",
        ),
        job(
            14,
            "archlinux-2026.12.01-x86_64.iso",
            1.43 * GB,
            "verifying",
            0.38,
            0.,
            "Checking existing data on disk",
        ),
    ];
    let categories = [
        "video",
        "compressed",
        "other",
        "compressed",
        "programs",
        "compressed",
        "compressed",
        "documents",
        "music",
        "video",
        "video",
        "datasets",
        "other",
        "other",
    ];
    for (job, category) in jobs.iter_mut().zip(categories) {
        job["categoryId"] = json!(category);
        if job["isQueued"] == true {
            job["startMode"] = json!("queue");
            job["queueId"] = json!(2);
            job["queueName"] = json!("Night queue");
        }
    }
    for (i, files, peers, seeds) in [
        (0usize, 9, 7, 4),
        (2, 1, 42, 148),
        (12, 1, 0, 0),
        (13, 1, 0, 0),
    ] {
        let j = &mut jobs[i];
        let hash = format!("847ade80641d{i:023x}aa7d8");
        j["url"] = json!(format!("magnet:?xt=urn:btih:{hash}"));
        j["destinationDirectory"] = json!(if i == 0 {
            r"C:\Users\me\Downloads\Torrents\Video"
        } else {
            r"C:\Users\me\Downloads\Torrents\Other"
        });
        j["requestedConnections"] = json!(0);
        j["activeConnections"] = json!(0);
        j["torrent"] = json!({
            "name":j["fileName"], "infoHash":hash, "hasMetadata":true, "source":"magnet",
            "fileCount":files,"wantedCount":files,"totalBytes":j["totalBytes"],"wantedBytes":j["totalBytes"],
            "peers":peers,"seeds":seeds,"checking":i==13,"seeding":i==2,
            "ratio":if i==2 {1.42} else {0.0},"uploaded":if i==2 {(8.69*GB) as u64} else {0},
            "uploadRate":if i==2 {4.6*MB} else {0.0},"seedGoal":"ratio","seedGoalValue":if i==2 {2.0} else {1.0}
        });
    }
    jobs[0]["estimatedRemaining"] = json!("02:34:00");
    let wiki = &mut jobs[1];
    wiki["url"] = json!(format!(
        "https://dumps.wikimedia.org/enwiki/20261201/{}",
        wiki["fileName"].as_str().unwrap()
    ));
    wiki["destinationDirectory"] = json!(r"C:\Users\me\Downloads\Compressed");
    wiki["estimatedRemaining"] = json!("00:03:14");
    jobs[3]["estimatedRemaining"] = json!("00:02:14");
    jobs[4]["failure"] =
        json!({"kind":"http","message":"HTTP 403","httpStatus":403,"isResumable":true});
    jobs[13]["estimatedRemaining"] = json!("00:01:05");
    jobs
}

fn desktop(jobs: &[Value], selected: usize) -> Desktop {
    let mut ui = Desktop::default();
    ui.dark = true;
    let active = jobs
        .iter()
        .filter(|j| j["state"] == "downloading" || j["state"] == "verifying")
        .count();
    let queued = jobs.iter().filter(|j| j["isQueued"] == true).count();
    ui.apply(Update::Ready {
        hello: json!({"hostVersion":"0.9.3","protocolVersion":1,"hostKind":"windows"}),
        snapshot: json!({"jobs":jobs,"settings":{
            "customCategories":[{"id":"datasets","name":"Datasets","extensions":["tar.gz"]}],
            "queues":[{"id":1,"name":"Main"},{"id":2,"name":"Night queue"}]
        },"status":{"hostVersion":"0.9.3","latestVersion":"0.9.4",
            "totalJobs":jobs.len(),"activeDownloads":active,"queuedDownloads":queued}}),
    });
    ui.select(jobs[selected]["id"].as_str().unwrap());
    ui
}

fn workspace(ui: &mut Desktop, jobs: &[Value]) {
    ui.broadcast("remote.listResult",json!({"ok":true,"jobs":[
        {"id":"10000000-0000-4000-8000-000000000001","provider":"torbox","providerName":"TorBox",
         "kind":"torrents","state":"waiting","stage":"metadataPending","itemId":"101",
         "name":"Fedora-KDE-Live-x86_64-42.iso (magnet)","status":"Checking if TorBox has it cached"},
        {"id":"10000000-0000-4000-8000-000000000002","provider":"torbox","providerName":"TorBox",
         "kind":"torrents","state":"waiting","stage":"queued","itemId":"102",
         "name":"debian-live-13.2.0-amd64-gnome.iso","status":"Queued on TorBox · 2nd in line"}
    ]}));
    let items: Vec<_> = [
        ("Fedora-KDE-Live-x86_64-42.iso", 2.6, "metadataPending"),
        ("debian-live-13.2.0-amd64-gnome.iso", 3.1, "queued"),
        ("tears-of-steel-4k-blender-foundation", 18.4, "ready"),
        ("ubuntu-25.10-desktop-amd64.iso", 6.12, "ready"),
        ("NASA_Apollo_Imagery_Archive", 9.6, "ready"),
        ("Sintel_2010_4K.mp4", 1.42, "ready"),
        ("open-images-v7-validation.tar.gz", 12.6, "ready"),
        ("archlinux-2026.12.01-x86_64.iso", 1.43, "ready"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, gb, stage))| {
        json!({
            "itemId":(101+i).to_string(),"provider":"torbox","kind":"torrents","name":name,
            "size":(gb*GB) as u64,"stage":stage,"cached":stage=="ready"
        })
    })
    .collect();
    ui.broadcast(
        "remote.item.result",
        json!({"ok":true,"items":items,"offset":0,"limit":100,"hasMore":false}),
    );
    ui.broadcast("sites.listResult",json!({"sites":[
        {"id":"s1","name":"oracle","kind":"sftp","host":"oracle.example.org","port":22,"reach":"ok"},
        {"id":"s2","name":"minipc","kind":"sftp","host":"minipc.example.org","port":22,"reach":"ok"},
        {"id":"s3","name":"notes","kind":"webdav","url":"https://notes.example.org/dav","reach":"ok"},
        {"id":"s4","name":"drive","kind":"drive","signedIn":true,"reach":"trouble"}
    ]}));
    let sets: Vec<_> = [
        (3usize, "downloading", "Waiting for part 2"),
        (5, "failed", "Password needed"),
        (6, "downloaded", "Not extracted"),
        (8, "completed", "Extracted"),
    ]
    .into_iter()
    .map(|(i, state, label)| {
        let j = &jobs[i];
        let first = if i == 3 {
            "apollo-imagery.part01.rar"
        } else {
            j["fileName"].as_str().unwrap()
        };
        let mut set = json!({
            "id":format!("20000000-0000-4000-8000-{i:012}"),"jobIds":[j["id"]],
            "name":j["fileName"],"directory":j["destinationDirectory"],"firstVolume":first,
            "volumes":[first],"state":state,"stateText":label,"needsPassword":i==5
        });
        if i == 5 {
            set["failureKind"] = json!("passwordRequired");
        }
        if i == 3 {
            set["downloadingVolumes"] = json!(["apollo-imagery.part02.rar"]);
        }
        set
    })
    .collect();
    ui.broadcast(
        "archive.listResult",
        json!({"sets":sets,"packagesWithPassword":[]}),
    );
    ui.broadcast(
        "torrent.networkResult",
        json!({"ok":true,"ran":true,"running":true,"dhtNodes":412}),
    );
}

fn history(ui: &mut Desktop, selected: &Value) {
    // One-second samples, oldest first. Only the aggregate reply carries upload history.
    let series = |seconds: usize, rate: f64| -> Vec<u64> {
        (0..seconds)
            .map(|i| {
                let age = (seconds - 1 - i) as f64;
                let factor = 1. - 0.56 * (age / 60.).min(1.) + 0.04 * (age / 3.).sin();
                (rate * factor).round() as u64
            })
            .collect()
    };
    ui.broadcast(
        "speed.historyResult",
        json!({
            "jobId":null,"start":"2026-12-15T14:00:00Z","intervalSeconds":1,
            "bytesPerSecond":series(3600,160.2*MB),"uploadBytesPerSecond":series(3600,4.6*MB)
        }),
    );
    ui.broadcast(
        "speed.historyResult",
        json!({
            "jobId":selected["id"],"start":"2026-12-15T14:59:00Z","intervalSeconds":1,
            "bytesPerSecond":series(60,selected["bytesPerSecond"].as_f64().unwrap())
        }),
    );
}

fn http_details(ui: &mut Desktop, wiki: &Value) {
    let total = wiki["totalBytes"].as_u64().unwrap();
    let received = wiki["receivedBytes"].as_u64().unwrap();
    let mut segments = Vec::new();
    let mut connections = Vec::new();
    for i in 0..8 {
        let start = i * total / 8;
        let end = (i + 1) * total / 8 - 1;
        let completed = (i + 1) * received / 8 - i * received / 8;
        segments.push(
            json!({"start":start,"end":end,"completed":completed,"isComplete":false,
            "fraction":completed as f64/(end-start+1) as f64}),
        );
        connections.push(json!({
            "id":format!("30000000-0000-4000-8000-{i:012}"),"host":"dumps.wikimedia.org",
            "rangeStart":start,"rangeEnd":end,"state":"downloading","receivedBytes":completed,
            "bytesPerSecond":wiki["bytesPerSecond"].as_f64().unwrap()/8.,
            "statusCode":206,"httpVersion":"2.0","startedAt":"2026-12-15T14:59:55Z"
        }));
    }
    ui.broadcast("job.connectionsResult", Value::Array(connections));
    ui.broadcast("job.segmentsResult", Value::Array(segments));
}

fn updates(jobs: &[Value]) -> Update {
    Update::Events(
        jobs.iter()
            .map(|j| {
                json!({
                    "protocolVersion":1,"type":"job.event","payload":{"eventType":"updated","job":j}
                })
            })
            .collect(),
    )
}

#[test]
fn main_http_renders_live_progress() {
    let mut jobs = main_jobs();
    let mut ui = desktop(&jobs, 1);
    workspace(&mut ui, &jobs);
    history(&mut ui, &jobs[1]);
    http_details(&mut ui, &jobs[1]);
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    canvas.save("main-http");
    let before = canvas.bitmap.pixels.clone();
    let wiki = &mut jobs[1];
    wiki["progress"] = json!(0.75);
    wiki["receivedBytes"] = json!(wiki["totalBytes"].as_u64().unwrap() * 3 / 4);
    wiki["bytesPerSecond"] = json!(42. * MB);
    wiki["estimatedRemaining"] = json!("00:02:17");
    ui.apply(updates(&jobs[1..2]));
    http_details(&mut ui, &jobs[1]);
    canvas.draw(&mut ui);
    // Check both surfaces independently; a status bar or graph repaint alone is insufficient.
    for (surface, xs, ys) in [
        ("list", 570..975, 110..610),
        ("inspector", 1190..1590, 50..265),
    ] {
        let changed = ys
            .map(|y| {
                xs.clone()
                    .filter(|&x| {
                        let i = (y * canvas.bitmap.width as usize + x) * 4;
                        before[i..i + 3] != canvas.bitmap.pixels[i..i + 3]
                    })
                    .count()
            })
            .sum::<usize>();
        assert!(changed > 50, "{surface}: only {changed} RGB pixels changed");
    }
}

#[test]
fn main_torrent_renders_swarm_changes() {
    let mut jobs = main_jobs();
    let mut ui = desktop(&jobs, 1);
    ui.filter("tor");
    ui.select(jobs[0]["id"].as_str().unwrap());
    workspace(&mut ui, &jobs);
    history(&mut ui, &jobs[0]);
    let trackers: Vec<_> = (1..=3)
        .map(|tier| {
            json!({
                "tier":tier,"url":format!("https://tracker{tier}.example.org/announce"),
                "status":"working","seeds":4,"peers":7,"nextAnnounce":900
            })
        })
        .collect();
    ui.broadcast(
        "torrent.trackersResult",
        json!({"ok":true,"running":true,"trackers":trackers}),
    );
    ui.broadcast(
        "torrent.piecesResult",
        json!({
            "ok":true,"running":true,"count":4700,"pieceLength":4194304,"have":1410,
            "ranges":[[0,899],[1500,2009]]
        }),
    );
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    canvas.save("main-torrent");
    let before = canvas.bitmap.pixels.clone();
    jobs[0]["torrent"]["peers"] = json!(125);
    jobs[0]["torrent"]["seeds"] = json!(39);
    ui.apply(updates(&jobs[..1]));
    canvas.draw(&mut ui);
    assert!(
        before
            .chunks_exact(4)
            .zip(canvas.bitmap.pixels.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count()
            > 50,
        "swarm counts did not repaint"
    );
}

#[test]
fn http_history_and_checkpoint_repaint_independently() {
    let jobs = main_jobs();
    let mut ui = desktop(&jobs, 1);
    let mut canvas = Canvas::new(1.);
    history(&mut ui, &jobs[0]); // Another job's history must not fill this Inspector.
    canvas.draw(&mut ui);
    let before = canvas.bitmap.pixels.clone();
    history(&mut ui, &jobs[1]);
    canvas.draw(&mut ui);
    assert!(
        before != canvas.bitmap.pixels,
        "speed history did not repaint"
    );
    http_details(&mut ui, &jobs[1]);
    canvas.draw(&mut ui);
    let before = canvas.bitmap.pixels.clone();
    ui.broadcast("job.segmentsResult", json!([]));
    canvas.draw(&mut ui);
    assert!(before != canvas.bitmap.pixels, "checkpoint did not repaint");
}

fn thread_cpu() -> Duration {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let [mut created, mut exited, mut kernel, mut user] = [zero; 4];
    // SAFETY: the current-thread pseudo-handle is always valid and all outputs are distinct.
    let ok = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

#[test]
#[ignore = "offscreen redraw timing; run in release mode with --ignored --nocapture"]
fn offscreen_redraw_500() {
    let mut jobs: Vec<_> = (1..=500)
        .map(|i| {
            let name = format!("dataset-{i:03}.tar.gz");
            if i <= 5 {
                job(
                    i,
                    &name,
                    10. * GB,
                    "downloading",
                    0.1,
                    32.,
                    "Active transfer",
                )
            } else {
                job(i, &name, 10. * GB, "completed", 1., 0., "Archive")
            }
        })
        .collect();
    let mut ui = desktop(&jobs, 0);
    let mut canvas = Canvas::new(1.5);
    canvas.draw(&mut ui);
    // Average across ticks to reduce the impact of Windows thread accounting granularity.
    const FRAMES: u32 = 10;
    let mut samples = [Duration::ZERO; 3];
    let start = Instant::now();
    let mut tick = 0;
    for sample in &mut samples {
        for _ in 0..FRAMES {
            tick += 1;
            let deadline = start + Duration::from_millis(500 * tick);
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            for j in &mut jobs[..5] {
                let received = j["receivedBytes"].as_u64().unwrap() + 16 * 1024 * 1024;
                j["receivedBytes"] = json!(received);
                j["progress"] = json!(received as f64 / (10. * GB));
            }
            ui.apply(updates(&jobs[..5]));
            let frame = Instant::now();
            canvas.draw(&mut ui);
            *sample += frame.elapsed();
            std::hint::black_box(&canvas.bitmap.pixels);
        }
        *sample /= FRAMES;
    }
    eprintln!(
        "Offscreen 500 jobs / 5 active, 150%, 2 Hz, 3 × {FRAMES} frames: elapsed/frame {samples:?} (excludes OS presentation and idle)"
    );
    samples.sort();
    eprintln!(
        "Median {:?}, worst {:?} elapsed per frame across runs",
        samples[1], samples[2]
    );
    // GetThreadTimes is quantized. Measure a sustained burst separately
    // instead of adding deltas from individual sub-tick draws.
    for sample in &mut samples {
        let cpu = thread_cpu();
        for _ in 0..200 {
            canvas.draw(&mut ui);
            std::hint::black_box(&canvas.bitmap.pixels);
        }
        *sample = (thread_cpu() - cpu) / 200;
        assert!(!sample.is_zero(), "thread CPU accounting unavailable");
    }
    samples.sort();
    eprintln!(
        "Unpaced 3 × 200 draws: CPU/frame {samples:?}, median {:?}, worst {:?}",
        samples[1], samples[2]
    );
}
