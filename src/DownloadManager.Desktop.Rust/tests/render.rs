#![cfg(windows)]
#[path = "render/options.rs"]
mod options;
#[path = "render/provider.rs"]
mod provider;
#[path = "render/queues.rs"]
mod queues;
#[path = "render/server_dialogs.rs"]
mod server_dialogs;
#[path = "render/sites.rs"]
mod sites;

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
const PACKAGE: &str = "40000000-0000-4000-8000-000000000001";

struct Canvas {
    gfx: Gfx,
    bitmap: Bitmap,
    scale: f32,
}

impl Canvas {
    fn new(scale: f32) -> Self {
        let scale = if std::env::var("INBOUND_PARITY_150").as_deref() == Ok("1") {
            1.5
        } else {
            scale
        };
        Self {
            gfx: Gfx::new(),
            bitmap: Bitmap::new((BOUNDS.w * scale) as u32, (BOUNDS.h * scale) as u32),
            scale,
        }
    }

    fn px(&self, dip: usize) -> usize {
        (dip as f32 * self.scale).round() as usize
    }

    fn draw(&mut self, ui: &mut Desktop) {
        ui.draw(
            &mut Painter::new(&mut self.bitmap, &mut self.gfx, self.scale),
            BOUNDS,
        );
    }

    fn capture(&mut self, ui: &mut Desktop, scene: &str) {
        self.draw(ui);
        self.save(scene);
    }

    // Scope dialog checks to the center so a toolbar badge or transport notice
    // alone cannot make a missing dialog pass.
    fn dialog_content(&self) -> Vec<u8> {
        let stride = self.bitmap.width as usize * 4;
        let height = self.bitmap.height as usize;
        self.bitmap
            .pixels
            .chunks_exact(stride)
            .take(height * 4 / 5)
            .skip(height / 5)
            .flat_map(|row| row[stride / 4..stride * 3 / 4].iter().copied())
            .collect()
    }

    fn capture_dialog(&mut self, ui: &mut Desktop, scene: &str) {
        let before = self.dialog_content();
        self.capture(ui, scene);
        assert!(
            before != self.dialog_content(),
            "{scene} left the dialog area unchanged"
        );
    }

    // Ignore changes to the shell, including connectivity notices, when checking tab content.
    fn inspector_body(&self) -> Vec<u8> {
        let stride = self.bitmap.width as usize * 4;
        let height = self.bitmap.height as usize;
        self.bitmap
            .pixels
            .chunks_exact(stride)
            .take(height * 9 / 10)
            .skip(height / 6)
            .flat_map(|row| row[stride * 3 / 4..].iter().copied())
            .collect()
    }

    fn save(&self, scene: &str) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(if self.scale == 1.5 {
            "../../artifacts/desktop-parity-150/native"
        } else {
            "../../artifacts/desktop-parity/native"
        });
        fs::create_dir_all(&dir).unwrap();
        let out = BufWriter::new(fs::File::create(dir.join(format!("{scene}.png"))).unwrap());
        let mut encoder = png::Encoder::new(out, self.bitmap.width, self.bitmap.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let rgb: Vec<u8> = self
            .bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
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

// Keep both volumes at stable indices 3 and 14 for the expanded package tests.
// The two waiting TorBox records are not JobDtos.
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
            "apollo-imagery.part01.rar",
            4.8 * GB,
            "completed",
            1.,
            0.,
            "Not extracted yet",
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
        job(
            15,
            "apollo-imagery.part02.rar",
            4.8 * GB,
            "downloading",
            0.04,
            34.2,
            "8 connections",
        ),
    ];
    for i in [3, 14] {
        jobs[i]["url"] = json!(format!(
            "https://archive.org/download/apollo/{}",
            jobs[i]["fileName"].as_str().unwrap()
        ));
    }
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
        "compressed",
    ];
    let last_try = [
        "15T14:52", "15T14:58", "15T11:20", "15T14:49", "15T13:07", "14T21:40", "14T19:12",
        "12T09:30", "10T22:05", "10T21:48", "", "", "13T18:20", "15T14:55", "15T14:51",
    ];
    for ((job, category), time) in jobs.iter_mut().zip(categories).zip(last_try) {
        job["categoryId"] = json!(category);
        if !time.is_empty() {
            job["updatedAt"] = json!(format!("2026-12-{time}:00Z"));
        }
    }
    // The list shows the zero-based queue ID plus one in Q.
    for (i, queue, name) in [(10, 0, "Main queue"), (11, 1, "Night queue")] {
        jobs[i]["startMode"] = json!("queue");
        jobs[i]["queueId"] = json!(queue);
        jobs[i]["queueName"] = json!(name);
    }
    for (i, files, peers, seeds, hash) in [
        (0usize, 9, 7, 4, "847ade80641d57b5cd77da6640b90f14408aa7d8"),
        (2, 1, 42, 148, "c9e15763f722f23e98a29decdfae341b98d53056"),
        (12, 1, 0, 0, "6a2b8b4f09e1c3f1d56dd1f4c57e1b2b9a0d71ce"),
        (13, 1, 0, 0, "0b1f6c7d4a9e38b25c01d4f7e86a3c92b5d7e1f0"),
    ] {
        let j = &mut jobs[i];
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
    jobs[0]["torrent"]["wantedCount"] = json!(7);
    jobs[0]["torrent"]["wantedBytes"] =
        json!(jobs[0]["totalBytes"].as_u64().unwrap() - 410 * 1024 * 1024 - 18 * 1024);
    let wiki = &mut jobs[1];
    wiki["url"] = json!(format!(
        "https://dumps.wikimedia.org/enwiki/20261201/{}",
        wiki["fileName"].as_str().unwrap()
    ));
    wiki["destinationDirectory"] = json!(r"C:\Users\me\Downloads\Compressed");
    wiki["estimatedRemaining"] = json!("00:03:14");
    wiki["canChangeSpeedLimit"] = json!(true);
    wiki["showCompletionDialog"] = json!(true);
    wiki["categoryIsAutomatic"] = json!(true);
    wiki["finalFilePath"] = json!(format!(
        r"{}\{}",
        wiki["destinationDirectory"].as_str().unwrap(),
        wiki["fileName"].as_str().unwrap()
    ));
    wiki["completionOptions"] =
        json!({"openFile":false,"systemAction":"none","forceSystemAction":false});
    let movie = &mut jobs[9];
    movie["url"] = json!(
        "https://download.blender.org/peach/bigbuckbunny_movies/big_buck_bunny_1080p_h264.mov"
    );
    movie["destinationDirectory"] = json!(r"C:\Users\me\Downloads\Video");
    movie["finalFilePath"] = json!(r"C:\Users\me\Downloads\Video\big_buck_bunny_1080p_h264.mov");
    movie["startedAt"] = json!("2026-12-10T21:48:00Z");
    movie["runStartedAt"] = movie["startedAt"].clone();
    movie["completedAt"] = json!("2026-12-10T21:48:37Z");
    movie["updatedAt"] = movie["completedAt"].clone();
    movie["isTerminal"] = json!(true);
    jobs[14]["estimatedRemaining"] = json!("00:02:14");
    jobs[4]["failure"] =
        json!({"kind":"http","message":"HTTP 403","httpStatus":403,"isResumable":true});
    jobs[13]["estimatedRemaining"] = json!("00:01:05");
    jobs
}

fn ready(jobs: &[Value]) -> Update {
    let active = jobs
        .iter()
        .filter(|j| j["state"] == "downloading" || j["state"] == "verifying")
        .count();
    let queued = jobs.iter().filter(|j| j["isQueued"] == true).count();
    Update::Ready {
        hello: json!({"hostVersion":"0.9.3","protocolVersion":1,"hostKind":"windows",
            "capabilities":["updater","archives","completionActions","programSettings","sites","remote","torrents","settings","settingsCompareAndSwap"]}),
        snapshot: json!({"jobs":jobs,"settings":{"revision":1,
            "customCategories":[{"id":"datasets","name":"Datasets","extensions":["tar.gz"]}],
            "queues":[{"id":0,"name":"Main queue"},{"id":1,"name":"Night queue"}],"defaultQueueId":0,
            "torrentSeedRatio":1.0,"torrentSeedHours":48
        },"status":{"hostVersion":"0.9.3","latestVersion":"0.9.4",
            "totalJobs":jobs.len(),"activeDownloads":active,"queuedDownloads":queued}}),
    }
}

fn desktop(jobs: &[Value], selected: usize) -> Desktop {
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(ready(jobs));
    ui.select(jobs[selected]["id"].as_str().unwrap());
    ui
}

fn workspace(ui: &mut Desktop, jobs: &[Value]) {
    workspace_with_reminder(ui, jobs, false);
}

fn workspace_with_reminder(ui: &mut Desktop, jobs: &[Value], show_reminder: bool) {
    if let Some(second) = jobs.get(14) {
        ui.broadcast("groups.changed",json!([{
            "id":PACKAGE,"name":"NASA_Apollo_Imagery_Archive","jobIds":[jobs[3]["id"],second["id"]]
        }]));
    }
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
        (3usize, "waiting", "Waiting for extraction"),
        (5, "failed", "Password needed"),
        (6, "downloaded", "Not extracted"),
        (8, "completed", "Extracted"),
    ]
    .into_iter()
    .map(|(i, state, label)| {
        let j = &jobs[i];
        let first = j["fileName"].as_str().unwrap();
        let mut set = json!({
            "id":format!("20000000-0000-4000-8000-{i:012}"),"jobIds":[j["id"]],
            "name":j["fileName"],"directory":j["destinationDirectory"],"firstVolume":first,
            "volumes":[first],"state":state,"stateText":label,"needsPassword":i==5
        });
        if i == 5 {
            set["failureKind"] = json!("passwordRequired");
        }
        if i == 3
            && let Some(second) = jobs.get(14)
        {
            set["downloadingVolumes"] = json!([second["fileName"]]);
            set["packageId"] = json!(PACKAGE);
            set["jobIds"] = json!([j["id"], second["id"]]);
            set["name"] = json!("apollo-imagery");
            set["volumes"] = json!([first, second["fileName"]]);
        }
        set
    })
    .collect();
    ui.broadcast(
        "archive.listResult",
        json!({"sets":sets,"packagesWithPassword":[]}),
    );
    // The reference shell keeps the locked row, but has no global reminder.
    // Dismiss this attempt exactly as a user would. Test the undismissed state
    // separately below; a new attempt must bring the reminder back.
    if !show_reminder {
        ui.command("archive.dismiss:20000000-0000-4000-8000-000000000005");
    }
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
    let rate = selected["bytesPerSecond"].as_f64().unwrap();
    // The 2.5% HTTP checkpoint contains only ~573 MiB. A whole minute
    // near 113.6 MiB/s would account for several times that many bytes.
    let minute = if selected["torrent"].is_object() {
        // Interpolate the swarm's eight equal time spans at the Host's 1 Hz
        // cadence. The last sample is the selected job's current rate.
        let weights = [4., 8., 16., 20., 18., 26., 29., 27., 31.];
        (0..60)
            .map(|i| {
                let position = i as f64 * 8. / 59.;
                let k = (position as usize).min(7);
                let weight = weights[k] + (weights[k + 1] - weights[k]) * (position - k as f64);
                (rate * weight / 31.).round() as u64
            })
            .collect()
    } else {
        series(60, rate)
    };
    let received = selected["receivedBytes"].as_u64().unwrap();
    let (start, samples) = if minute.iter().sum::<u64>() > received {
        // The mockup's nine HTTP samples measured from its zero baseline (38).
        let ramp = [0., 4., 10., 16., 14., 22., 24., 23., 28.]
            .map(|weight| (rate * weight / 28.).round() as u64);
        assert!(ramp.iter().sum::<u64>() <= received);
        ("2026-12-15T14:59:51Z", ramp.to_vec())
    } else {
        ("2026-12-15T14:59:00Z", minute)
    };
    ui.broadcast(
        "speed.historyResult",
        json!({
            "jobId":selected["id"],"start":start,"intervalSeconds":1,
            "bytesPerSecond":samples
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
            "id":format!("30000000-0000-4000-8000-{i:012}"),"host":wiki["url"].as_str().unwrap().split('/').nth(2),
            "rangeStart":start,"rangeEnd":end,"state":"downloading","receivedBytes":completed,
            "bytesPerSecond":wiki["bytesPerSecond"].as_f64().unwrap()/8.,
            "statusCode":206,"httpVersion":"2.0","startedAt":"2026-12-15T14:59:51Z"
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

fn common_workspace(jobs: &[Value]) -> Desktop {
    let mut ui = desktop(jobs, 1);
    workspace(&mut ui, jobs);
    ui
}

fn http_workspace(jobs: &[Value]) -> Desktop {
    http_workspace_with_reminder(jobs, false)
}

fn http_workspace_with_reminder(jobs: &[Value], show_reminder: bool) -> Desktop {
    let mut ui = desktop(jobs, 1);
    workspace_with_reminder(&mut ui, jobs, show_reminder);
    history(&mut ui, &jobs[1]);
    http_details(&mut ui, &jobs[1]);
    ui
}

#[test]
fn main_http_renders_live_progress() {
    let mut jobs = main_jobs();
    let mut ui = http_workspace(&jobs);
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
        let xs = canvas.px(xs.start)..canvas.px(xs.end);
        let changed = (canvas.px(ys.start)..canvas.px(ys.end))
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

fn torrent_workspace(jobs: &[Value]) -> Desktop {
    let mut update = ready(jobs);
    if let Update::Ready { hello, snapshot } = &mut update {
        hello["capabilities"].as_array_mut().unwrap().extend([
            json!("torrentSourceGuard"),
            json!("remoteOrdinaryWeb"),
            json!("folderPicker"),
        ]);
        snapshot["settings"]["torrentsEnabled"] = json!(true);
    }
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(update);
    workspace(&mut ui, jobs);
    ui.filter("tor");
    ui.select(jobs[0]["id"].as_str().unwrap());
    let torrent = &jobs[0]["torrent"];
    ui.broadcast(
        "torrent.optionsResult",
        json!({"ok":true,"running":true,"options":{
            "jobId":jobs[0]["id"],"seedGoal":torrent["seedGoal"],
            "seedGoalValue":torrent["seedGoalValue"],"sequential":false
        }}),
    );
    history(&mut ui, &jobs[0]);
    let trackers: Vec<_> = ["working", "updating", "error"]
        .into_iter()
        .enumerate()
        .map(|(tier, status)| {
            json!({
                "tier":tier,"url":format!("udp://tracker{tier}.example.org:1337/announce"),
                "status":status,"seeds":if tier==0 {565} else {-1},"peers":7,"nextAnnounce":900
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
    ui
}

#[test]
fn main_torrent_renders_swarm_changes() {
    let mut jobs = main_jobs();
    let mut ui = torrent_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    canvas.capture(&mut ui, "main-torrent");
    let before = canvas.bitmap.pixels.clone();
    jobs[0]["torrent"]["peers"] = json!(125);
    jobs[0]["torrent"]["seeds"] = json!(39);
    ui.apply(updates(&jobs[..1]));
    canvas.draw(&mut ui);
    assert!(
        before
            .as_chunks::<4>()
            .0
            .iter()
            .zip(canvas.bitmap.pixels.as_chunks::<4>().0.iter())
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

#[test]
fn http_tabs_follow_connection_and_limit_updates() {
    let mut jobs = main_jobs();
    let mut ui = http_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    ui.command("inspector.tab:1");
    canvas.capture(&mut ui, "main-http--connections-8");
    let connections = canvas.inspector_body();
    let docked = canvas.bitmap.pixels.clone();
    ui.command("inspector.popout");
    canvas.draw(&mut ui);
    assert!(
        docked != canvas.bitmap.pixels,
        "expanded connection view did not open"
    );
    ui.command("inspector.popout");
    canvas.draw(&mut ui);
    assert!(
        docked == canvas.bitmap.pixels,
        "restoring the dock lost connection state"
    );
    ui.broadcast("job.connectionsResult", json!([]));
    ui.broadcast("job.segmentsResult", json!([]));
    canvas.draw(&mut ui);
    assert!(
        connections != canvas.inspector_body(),
        "cleared ranges still displayed"
    );
    ui.command("inspector.tab:2");
    canvas.capture(&mut ui, "main-http--limits-done");
    let limits = canvas.inspector_body();
    jobs[1]["speedLimitBytesPerSecond"] = json!(2 * 1024 * 1024);
    jobs[1]["showCompletionDialog"] = json!(false);
    ui.apply(updates(&jobs[1..2]));
    canvas.draw(&mut ui);
    assert!(
        limits != canvas.inspector_body(),
        "limits tab ignored the updated JobDto"
    );
}

fn torrent_files() -> Value {
    let files: Vec<_> = [
        ("tears_of_steel_4k.mkv", 17.9 * GB, "high"),
        ("tears_of_steel_4k.en.srt", 112. * 1024., "normal"),
        ("tears_of_steel_4k.de.srt", 108. * 1024., "normal"),
        ("README.txt", 3072., "normal"),
        ("LICENSE.txt", 2048., "normal"),
        ("posters/poster_1.png", 6.1 * MB, "low"),
        ("posters/poster_2.png", 5.8 * MB, "low"),
        ("making-of/making_of_720p.mp4", 410. * MB, "skip"),
        ("making-of/commentary.txt", 18. * 1024., "skip"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (path, size, priority))| {
        let wanted = priority != "skip";
        json!({"index":index,"path":path,"size":size.round() as u64,"priority":priority,
            "wanted":wanted,"done":if wanted {(size*0.30) as u64} else {0}})
    })
    .collect();
    json!({"ok":true,"files":files})
}

fn torrent_peers() -> Value {
    let peers: Vec<_> = [
        ("qBittorrent 5.3", 1., 19.9 * MB),
        ("qBittorrent 5.1", 1., 875. * 1024.),
        ("libtorrent 2.0", 0.99, 70. * 1024.),
        ("Transmission 4.0", 1., 0.),
        ("libtorrent 2.0", 0.56, 0.),
        ("Transmission 4.0", 0.31, 0.),
        ("qBittorrent 5.3", 1., 0.),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (client, progress, rate))| {
        let mut flags = vec!["outgoing"];
        if i != 0 {
            flags.push("utp");
        }
        if progress == 1. {
            flags.push("seed");
        }
        json!({"address":format!("192.0.2.{}",i+1),"port":6881,"client":client,"flags":flags,
            "progress":progress,"downloadRate":rate as u64,"uploadRate":0})
    })
    .collect();
    json!({"ok":true,"running":true,"peers":peers})
}

#[test]
fn torrent_tabs_render_their_own_replies() {
    let jobs = main_jobs();
    let mut ui = torrent_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    let mut bodies = Vec::new();
    for (tab, suffix) in [
        (1, "files-9"),
        (2, "peers-7"),
        (3, "trackers-3"),
        (4, "pieces"),
        (5, "options"),
    ] {
        ui.command(&format!("inspector.tab:{tab}"));
        // The offscreen client has no pipe; dismiss its send notice before replaying the reply.
        ui.command("dismiss");
        match tab {
            1 => ui.broadcast("torrent.filesResult", torrent_files()),
            2 => ui.broadcast("torrent.peersResult", torrent_peers()),
            5 => ui.broadcast(
                "torrent.optionsResult",
                json!({"ok":true,"running":true,
                "options":{"jobId":jobs[0]["id"],"downloadLimit":0,"uploadLimit":0,
                           "seedGoal":"global","sequential":false}}),
            ),
            _ => {} // Tracker counts and piece totals already arrived for Overview.
        }
        canvas.capture(&mut ui, &format!("main-torrent--{suffix}"));
        let body = canvas.inspector_body();
        assert!(
            !bodies.contains(&body),
            "{suffix} reused a previous tab's content"
        );
        bodies.push(body);
    }
    ui.command("inspector.tab:1");
    ui.broadcast("torrent.filesResult", torrent_files());
    canvas.draw(&mut ui);
    assert!(
        bodies[0] == canvas.inspector_body(),
        "returning to Files changed its contents"
    );
    let mut nested = torrent_files();
    let mut previous = None;
    for leaf in ["file-0.bin", "file-3.bin"] {
        nested["files"][0]["path"] = json!(format!("{}\\{leaf}", "abcdef".repeat(12)));
        ui.broadcast("torrent.filesResult", nested.clone());
        canvas.draw(&mut ui);
        let body = canvas.inspector_body();
        assert!(
            previous.as_ref() != Some(&body),
            "long folder hid the filename"
        );
        previous = Some(body);
    }
    ui.broadcast("torrent.filesResult", json!({"ok":true,"files":[]}));
    canvas.draw(&mut ui);
    assert!(
        previous.unwrap() != canvas.inspector_body(),
        "an empty reply left stale files visible"
    );
}

#[test]
fn column_chooser_and_search_restore_the_list() {
    let jobs = main_jobs();
    let mut ui = http_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    // mainInit("j0", { insp: false }) keeps enwiki highlighted. Reapplying
    // the All filter here would clear the selection.
    ui.command("inspector");
    canvas.draw(&mut ui);
    let default = canvas.bitmap.pixels.clone();
    for key in ["q", "ext", "ratio", "uploaded", "lastTry"] {
        ui.command(&format!("column:{key}"));
    }
    ui.command("columns");
    canvas.capture(&mut ui, "main-columns");
    ui.command("cancel");
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels != default,
        "closing the chooser discarded changes"
    );
    ui.command("column:reset");
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels == default,
        "reset did not restore default columns"
    );
    ui.search("enwiki");
    canvas.draw(&mut ui);
    let matching = canvas.bitmap.pixels.clone();
    ui.search("no-such-download");
    canvas.draw(&mut ui);
    assert!(
        matching != canvas.bitmap.pixels,
        "search did not update the list"
    );
}

#[test]
fn cancelling_overlays_preserves_the_torrent_selection() {
    let jobs = main_jobs();
    let mut ui = torrent_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let selected = canvas.bitmap.pixels.clone();
    for (action, scene) in [
        ("palette", "palette"),
        ("add", "smart-add-draft"),
        ("delete", "confirmations"),
    ] {
        if action == "add" {
            ui.prefill(SMART_LINKS);
        } else {
            ui.command(action);
        }
        canvas.capture(&mut ui, scene);
        assert!(canvas.bitmap.pixels != selected, "{scene} failed to open");
        if action == "delete" {
            let unchecked = canvas.bitmap.pixels.clone();
            ui.command("confirm.toggleFiles");
            canvas.draw(&mut ui);
            assert!(
                canvas.bitmap.pixels != unchecked,
                "delete-files checkbox ignored"
            );
        }
        ui.command(if action == "add" {
            "add.cancel"
        } else {
            "cancel"
        });
        canvas.draw(&mut ui);
        assert!(
            canvas.bitmap.pixels == selected,
            "{scene} cancellation did not restore selection"
        );
    }
}

const SMART_LINKS: &str = concat!(
    "https://cdimage.debian.org/debian-cd/current/amd64/iso-dvd/debian-13.2.0-amd64-DVD-1.iso\n",
    "magnet:?xt=urn:btih:847ade80641d57b5cd77da6640b90f14408aa7d8&dn=tears-of-steel-4k-blender-foundation\n",
    "https://archive.org/download/BigBuckBunny_124/Content/big_buck_bunny_720p_surround.mp4\n",
    "https://data.example.org/open-data/survey-[01-03].csv.gz"
);

#[test]
fn smart_add_checked_routes() {
    use inbound_desktop::add::{Add, draw};

    let jobs = main_jobs();
    let mut ui = torrent_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    let mut capture = |add: &mut Add, scene: &str| {
        canvas.draw(&mut ui);
        let mut controls = Vec::new();
        draw(
            &mut Painter::new(&mut canvas.bitmap, &mut canvas.gfx, canvas.scale),
            BOUNDS,
            add,
            true,
            &mut |_, id| controls.push(id.to_owned()),
        );
        canvas.save(scene);
        controls
    };
    let Update::Ready { mut snapshot, .. } = ready(&jobs) else {
        unreachable!()
    };
    let folder = r"C:\Users\me\Downloads";
    snapshot["settings"]["favoriteFolders"] = json!([{"name":"Downloads","path":folder}]);
    let mut add = Add::default();
    add.set_route_capabilities(&json!({"capabilities":["torrents","remoteOrdinaryWeb"]}));
    snapshot["settings"]["torrentsEnabled"] = json!(true);
    add.set_provider_configured(true);
    add.reply("jobs.snapshot", &snapshot);
    add.set_links(SMART_LINKS);
    add.action("add.review.open");
    for i in 0..6 {
        let action = if i == 0 {
            "add.review.check"
        } else {
            "add.next"
        };
        let (kind, request) = add.action(action).unwrap();
        assert_eq!(kind, "remote.classify");
        assert_eq!(request["withFiles"], i == 1);
        let reply = if i == 1 {
            json!({"ok":true,"kind":"magnet","provider":"torbox","providerName":"TorBox",
                "itemKind":"torrents","cached":true,"files":[{"fileId":"1",
                    "relativePath":"tears-of-steel-4k.mkv","size":(18.4*GB) as u64,
                    "selectable":true,"infected":false}]})
        } else {
            json!({"ok":true,"kind":"ordinaryLink","checkIncomplete":false,"webProvider":"torbox","webAccountRevision":"reviewed"})
        };
        add.reply("remote.classifyResult", &reply);
    }
    add.action("add.review.done");
    assert_eq!(add.action("add.browse").unwrap().0, "host.pickFolder");
    add.reply("host.folderPicked", &json!({"ok":true,"path":folder}));
    for (i, size) in [4.38 * GB, 421. * MB, 2. * MB, 3. * MB, 4. * MB]
        .into_iter()
        .enumerate()
    {
        let action = if i == 0 { "add.check" } else { "add.next" };
        let (kind, request) = add.action(action).unwrap();
        assert_eq!(kind, "file.metadata");
        assert_eq!(request["headers"], json!({}));
        assert!(request["url"].as_str().unwrap().starts_with("https://"));
        add.reply(
            "file.metadataResult",
            &json!({"ok":true,"totalBytes":size as u64}),
        );
    }
    let controls = capture(&mut add, "smart-add");
    for id in [
        "add.row.1",
        "add.expand.3",
        "add.start",
        "add.check",
        "add.route.0",
        "add.route.1",
        "add.route.2",
    ] {
        assert!(controls.iter().any(|c| c == id), "missing {id}");
    }

    for (line, size, scene) in [
        (0, 4.38 * GB, "smart-add-iso"),
        (2, 421. * MB, "smart-add-video"),
    ] {
        let mut single = Add::default();
        single.reply("jobs.snapshot", &snapshot);
        let url = SMART_LINKS.lines().nth(line).unwrap();
        single.set_links(url);
        let (kind, request) = single.action("add.check").unwrap();
        assert_eq!(kind, "file.metadata");
        assert_eq!(request["url"], url);
        single.reply(
            "file.metadataResult",
            &json!({"ok":true,"fileName":url.rsplit('/').next().unwrap(),"totalBytes":size as u64}),
        );
        capture(&mut single, scene);
    }
    let mut magnet = Add::default();
    magnet.set_route_capabilities(&json!({"capabilities":["torrents","remoteOrdinaryWeb"]}));
    magnet.reply("jobs.snapshot", &snapshot);
    magnet.set_provider_configured(true);
    magnet.set_links(SMART_LINKS.lines().nth(1).unwrap());
    magnet.action("add.review.open");
    assert_eq!(
        magnet.action("add.review.check").unwrap().0,
        "remote.classify"
    );
    magnet.reply(
        "remote.classifyResult",
        &json!({"ok":true,"kind":"magnet",
        "provider":"torbox","providerName":"TorBox","cached":true}),
    );
    magnet.action("add.review.done");
    let compact = capture(&mut magnet, "redesign-cached");
    assert!(compact.iter().any(|id| id == "add.advanced"));
    assert!(compact.iter().any(|id| id == "add.routeLocal"));
    magnet.action("add.advanced");
    let expanded = capture(&mut magnet, "redesign-expanded");
    assert!(expanded.len() > compact.len());
}

#[test]
fn disconnected_footer_tracks_the_last_snapshot_without_opening_updates() {
    let mut ui = Desktop::default();
    ui.dark = true;
    let mut canvas = Canvas::new(1.);
    let mut previous = None;
    for version in ["0.9.4", "0.9.5"] {
        let mut snapshot_update = ready(&[]);
        if let Update::Ready { snapshot, .. } = &mut snapshot_update {
            snapshot["status"]["latestVersion"] = json!(version);
        }
        ui.apply(snapshot_update);
        ui.apply(Update::Offline);
        canvas.draw(&mut ui);
        let start = canvas.px(972) * canvas.bitmap.width as usize * 4;
        let footer = canvas.bitmap.pixels[start..].to_vec();
        if let Some(old) = previous.replace(footer) {
            assert!(old != canvas.bitmap.pixels[start..], "stale version badge");
        }
        let offline = canvas.bitmap.pixels.clone();
        ui.apply(Update::Offline);
        ui.command("update");
        canvas.draw(&mut ui);
        assert!(
            offline == canvas.bitmap.pixels,
            "offline updater changed UI"
        );
    }
}

#[test]
fn offline_inspector_retains_checkpoints_and_history_but_not_live_metrics() {
    let jobs = main_jobs();
    let mut canvas = Canvas::new(1.);
    for remote in [false, true] {
        let mut render = |history_loaded: bool, ranges_loaded: bool, live: bool| {
            let mut ui = common_workspace(&jobs);
            if history_loaded {
                history(&mut ui, &jobs[1]);
            }
            if ranges_loaded {
                http_details(&mut ui, &jobs[1]);
            }
            if !live {
                let mut wiki = jobs[1].clone();
                wiki["bytesPerSecond"] = Value::Null;
                wiki["estimatedRemaining"] = Value::Null;
                wiki["activeConnections"] = Value::Null;
                ui.apply(updates(&[wiki]));
                ui.broadcast("job.connectionsResult", json!([]));
            }
            if remote {
                ui.connection_error("home-nas.lan");
            } else {
                ui.apply(Update::Offline);
            }
            canvas.draw(&mut ui);
            canvas.inspector_body()
        };
        let cached = render(true, true, true);
        assert!(cached != render(false, true, true), "lost cached history");
        assert!(cached != render(true, false, true), "lost cached segments");
        assert!(
            cached == render(true, true, false),
            "live metrics leaked offline"
        );
    }
}

#[test]
fn disconnected_rail_keeps_complete_catalog_count_but_not_page_sizes() {
    let jobs = main_jobs();
    let mut canvas = Canvas::new(1.);
    let mut render = |offset: usize, more: bool, n: usize| {
        let mut ui = common_workspace(&jobs);
        let items: Vec<_> = (0..n)
            .map(|i| json!({"provider":"torbox","kind":"torrents","itemId":i.to_string()}))
            .collect();
        ui.broadcast(
            "remote.item.result",
            json!({"ok":true,"items":items,"offset":offset,"limit":50,"hasMore":more}),
        );
        ui.apply(Update::Offline);
        canvas.draw(&mut ui);
        canvas
            .bitmap
            .pixels
            .chunks_exact(canvas.bitmap.width as usize * 4)
            .flat_map(|row| row[..canvas.px(190) * 4].iter().copied())
            .collect::<Vec<_>>()
    };
    let complete = render(0, false, 8);
    assert!(complete != render(0, false, 7), "missing cached item count");
    let partial = render(0, true, 8);
    assert!(partial != complete, "first page shown as a total");
    assert!(
        partial == render(50, false, 7),
        "last page shown as a total"
    );
}

#[test]
fn loading_empty_and_failed_connections_are_distinct() {
    let mut ui = Desktop::default();
    ui.dark = true;
    let mut canvas = Canvas::new(1.);
    canvas.capture(&mut ui, "main-loading");
    let loading = canvas.bitmap.pixels.clone();
    ui.apply(ready(&[]));
    canvas.capture(&mut ui, "main-empty");
    let empty = canvas.bitmap.pixels.clone();
    assert!(
        loading != empty,
        "a connected empty snapshot still looks like loading"
    );

    let jobs = main_jobs();
    let mut ui = http_workspace(&jobs);
    canvas.draw(&mut ui);
    let online = canvas.bitmap.pixels.clone();
    ui.apply(Update::Offline);
    canvas.capture(&mut ui, "main-disconnected");
    let disconnected = canvas.bitmap.pixels.clone();
    assert!(disconnected != online && disconnected != empty && disconnected != loading);
    for command in ["speed", "inspector.tab:1", "inspector.delete", "delete"] {
        ui.command(command);
        canvas.draw(&mut ui);
        assert!(
            canvas.bitmap.pixels == disconnected,
            "{command} opened offline"
        );
    }
    for (action, index) in [("refreshUrl", 4), ("password", 5), ("extract", 6)] {
        ui.command(&format!("{action}:{}", jobs[index]["id"].as_str().unwrap()));
        canvas.draw(&mut ui);
        assert!(
            canvas.bitmap.pixels == disconnected,
            "{action} opened offline"
        );
    }
    let mut ui = http_workspace(&jobs);
    ui.connection_error("home-nas.lan");
    canvas.capture(&mut ui, "main-error");
    assert!(
        canvas.bitmap.pixels != disconnected && canvas.bitmap.pixels != online,
        "managed server error needs its own connection state"
    );
    ui.apply(ready(&[]));
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels == empty,
        "reconnecting left stale host state"
    );
}

#[test]
fn provider_and_extraction_filters_follow_their_own_snapshots() {
    let jobs = main_jobs();
    let mut canvas = Canvas::new(1.);
    for (filter, scene, kind, clear) in [
        (
            "waitTB",
            "main-waiting",
            "remote.listResult",
            json!({"ok":true,"jobs":[]}),
        ),
        (
            "extractions",
            "main-extractions",
            "archive.listResult",
            json!({"sets":[],"packagesWithPassword":[]}),
        ),
    ] {
        let mut ui = http_workspace_with_reminder(&jobs, filter == "extractions");
        ui.command("inspector");
        ui.filter(filter);
        if filter == "extractions" {
            ui.select(jobs[5]["id"].as_str().unwrap());
        }
        canvas.capture(&mut ui, scene);
        let populated = canvas.bitmap.pixels.clone();
        ui.broadcast(kind, clear);
        canvas.draw(&mut ui);
        assert!(populated != canvas.bitmap.pixels, "{scene} kept stale rows");
    }
}

fn package_workspace(jobs: &[Value]) -> Desktop {
    let second = &jobs[14];
    let second_id = second["id"].as_str().unwrap();
    let mut ui = desktop(jobs, 1);
    workspace(&mut ui, jobs);
    ui.command(&format!("expand:{PACKAGE}"));
    ui.command(&format!("package:{PACKAGE}"));
    ui.command(&format!("inspector.file:{second_id}"));
    history(&mut ui, second);
    http_details(&mut ui, second);
    ui
}

#[test]
fn package_tabs_and_selected_volume() {
    let jobs = main_jobs();
    let first_id = jobs[3]["id"].as_str().unwrap();
    let second = &jobs[14];
    let second_id = second["id"].as_str().unwrap();
    let mut ui = package_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    canvas.capture(&mut ui, "main-package");
    let active = canvas.inspector_body();
    ui.command("inspector.tab:1");
    canvas.capture(&mut ui, "main-package--extraction");
    let extraction = canvas.inspector_body();
    ui.command("inspector.tab:0");
    ui.command(&format!("inspector.file:{first_id}"));
    canvas.capture(&mut ui, "main-package--p1a");
    let completed = canvas.inspector_body();
    assert!(
        extraction != active && extraction != completed,
        "archive controls did not replace Files"
    );
    assert!(active != completed, "selected volume did not change");
    ui.command(&format!("inspector.file:{second_id}"));
    http_details(&mut ui, second);
    canvas.draw(&mut ui);
    assert!(
        canvas.inspector_body() == active,
        "the second volume lost its details"
    );
}

#[test]
fn package_cancellation_requires_confirmation() {
    let mut ui = package_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let files = canvas.inspector_body();
    ui.command("inspector.cancelPackage");
    canvas.capture_dialog(&mut ui, "confirm-package");
    ui.command("cancel");
    canvas.draw(&mut ui);
    assert!(
        files == canvas.inspector_body(),
        "keeping the package did not restore its active file"
    );
}

fn changelog() -> Value {
    json!({"versions":[{"version":"0.9.3","date":"2026-11-12","sections":[
        {"title":"New","items":[
            {"tags":["desktop"],"text":"Smart Add takes URLs, numbered ranges, magnet links, .torrent files and link containers in one box."},
            {"tags":["desktop"],"text":"The Inspector shows a torrent's files, peers, trackers and pieces beside the list."},
            {"tags":["desktop"],"text":"Choose which columns the download list shows."},
            {"tags":["extension"],"text":"The popup lists recent downloads."}
        ]},
        {"title":"Fixed","items":[
            {"tags":["desktop"],"text":"Extraction passwords are remembered per package."},
            {"tags":["desktop"],"text":"Remote files shows free space for This PC."},
            {"tags":["extension"],"text":"The extension reports failed handoffs."}
        ]}
    ]}]})
}

#[test]
fn information_dialogs_and_host_refreshes() {
    let jobs = main_jobs();
    let mut canvas = Canvas::new(1.);
    let mut ui = http_workspace(&jobs);
    canvas.draw(&mut ui);
    let list = canvas.dialog_content();
    ui.command("about");
    canvas.capture_dialog(&mut ui, "about");
    let about = canvas.dialog_content();
    ui.command("info.notices");
    canvas.draw(&mut ui);
    assert!(about != canvas.dialog_content(), "notices did not open");
    ui.command("info.back");
    canvas.draw(&mut ui);
    assert!(about == canvas.dialog_content(), "Back lost About");
    ui.command("info.close");
    canvas.draw(&mut ui);
    assert!(list == canvas.dialog_content());

    ui.command("browser-ext");
    ui.broadcast(
        "host.statusResult",
        json!({
            "hostVersion":"0.9.3","protocolVersion":1,"nativeHostRegistered":true,
            "browserIntegration":"enabled","extensionsSeen":{
                "chrome":"2026-11-12T10:25:00Z","edge":"2026-11-12T11:40:00Z"
            }
        }),
    );
    canvas.capture_dialog(&mut ui, "browser-ext");
    let two_browsers = canvas.dialog_content();
    ui.broadcast("extensions.seen",json!({"seen":{
        "chrome":"2026-11-12T10:25:00Z","edge":"2026-11-12T11:40:00Z","firefox":"2026-12-15T15:00:00Z"
    }}));
    canvas.draw(&mut ui);
    assert!(
        two_browsers != canvas.dialog_content(),
        "newly connected Firefox was not shown"
    );
    ui.command("info.close");
    canvas.draw(&mut ui);
    ui.command("whats-new");
    assert!(ui.preview_release("0.9.3", changelog()));
    canvas.capture_dialog(&mut ui, "whats-new");
    let collapsed = canvas.dialog_content();
    ui.command("info.elsewhere");
    canvas.draw(&mut ui);
    assert!(
        collapsed != canvas.dialog_content(),
        "extension notes did not expand"
    );
}

#[test]
fn statistics_follow_the_host_instead_of_the_retained_list() {
    let mut ui = http_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    ui.command("statistics");
    let mut stats = json!({
        "capturedAt":"2026-12-15T15:03:12Z","firstRecordedAt":"2026-03-03T12:00:00Z",
        "recordedBytes":(1.84*1024.*GB) as u64,"completedBytes":(1.71*1024.*GB) as u64,
        "completedTodayBytes":(38.4*GB) as u64,"bytesPerSecond":160.2*MB,
        "completedCount":1284,"completedTodayCount":7,"failedCount":23,"cancelledCount":41,
        "retainedCount":14,"archivedCount":1317,"activeCount":4,"queuedCount":2,"pausedCount":1
    });
    ui.broadcast("statistics.result", stats.clone());
    canvas.capture_dialog(&mut ui, "statistics");
    let before = canvas.dialog_content();
    stats["completedCount"] = json!(9001);
    stats["archivedCount"] = json!(9034);
    ui.broadcast("statistics.result", stats);
    canvas.draw(&mut ui);
    assert!(
        before != canvas.dialog_content(),
        "archive statistics stayed stale"
    );
}

#[test]
fn update_offer_progress_and_verified_download() {
    let mut ui = http_workspace(&main_jobs());
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    ui.command("update");
    canvas.capture_dialog(&mut ui, "update-checking");
    let size = (11.2 * MB).round() as u64;
    let hash = "ab".repeat(32);
    ui.broadcast("update.checkResult",json!({
        "ok":true,"status":"updateAvailable","installedVersion":"0.9.3","availableVersion":"0.9.4",
        "installerUrl":"https://updates.example.org/Inbound-0.9.4.exe","size":size,"sha256":hash,
        "notes":[
            {"tags":["windows"],"text":"Resuming a download after the server changed its address now works."},
            {"tags":["desktop"],"text":"The download list remembers its columns for torrent views separately."},
            {"tags":["windows"],"text":"Fixed a crash when a .torrent file was dropped on a minimised window."},
            {"tags":["extension"],"text":"The popup can pause a download."},
            {"tags":["extension"],"text":"The popup can resume a download."},
            {"tags":["webui"],"text":"The web view remembers its filters."}
        ]
    }));
    canvas.capture_dialog(&mut ui, "update");
    ui.command("update.download");
    let progress = |version: &str, received: u64| {
        json!({
            "stage":"downloading","version":version,"receivedBytes":received,"totalBytes":size
        })
    };
    ui.broadcast(
        "update.progress",
        progress("0.9.4", (5.2 * MB).round() as u64),
    );
    canvas.capture_dialog(&mut ui, "update-downloading");
    let partial = canvas.dialog_content();
    ui.broadcast("update.progress", progress("0.9.5", size));
    canvas.draw(&mut ui);
    assert!(
        partial == canvas.dialog_content(),
        "a different version advanced this download"
    );
    ui.broadcast("update.progress", progress("0.9.4", size));
    canvas.draw(&mut ui);
    assert!(
        partial != canvas.dialog_content(),
        "download progress remained frozen"
    );
    ui.broadcast(
        "update.downloadResult",
        json!({"ok":true,"size":size,"sha256":hash}),
    );
    canvas.capture_dialog(&mut ui, "update-ready");
}

#[test]
fn editing_properties_can_be_cancelled() {
    let jobs = main_jobs();
    let mut canvas = Canvas::new(1.);
    let mut ui = http_workspace(&jobs);
    canvas.draw(&mut ui);
    let list = canvas.dialog_content();
    ui.command("properties");
    canvas.capture_dialog(&mut ui, "properties");
    let properties = canvas.dialog_content();
    ui.command("properties.category");
    canvas.draw(&mut ui);
    let menu = canvas.dialog_content();
    assert!(properties != menu, "category menu did not open");
    ui.command("properties.cancel");
    canvas.draw(&mut ui);
    assert!(
        menu != canvas.dialog_content() && list != canvas.dialog_content(),
        "cancel should close the menu before the form"
    );
    ui.command("properties.cancel");
    canvas.draw(&mut ui);
    assert!(
        list == canvas.dialog_content(),
        "properties did not return to the list"
    );
}

#[test]
fn completed_file_deletion_can_be_declined() {
    let jobs = main_jobs();
    let mut canvas = Canvas::new(1.);
    let mut ui = desktop(&jobs, 9);
    workspace(&mut ui, &jobs);
    canvas.draw(&mut ui);
    let list = canvas.dialog_content();
    ui.command("completion");
    canvas.capture_dialog(&mut ui, "completion");
    let completion = canvas.dialog_content();
    ui.command("properties.delete");
    canvas.draw(&mut ui);
    let confirmation = canvas.dialog_content();
    assert!(completion != confirmation, "missing deletion confirmation");
    ui.command("properties.cancel");
    canvas.draw(&mut ui);
    assert!(
        confirmation != canvas.dialog_content() && list != canvas.dialog_content(),
        "declining deletion lost the completion dialog"
    );
    ui.command("properties.cancel");
    canvas.draw(&mut ui);
    assert!(list == canvas.dialog_content(), "completion did not close");
}

#[test]
fn new_password_attempt_shows_a_dismissible_notice_outside_extractions() {
    let jobs = main_jobs();
    let mut ui = http_workspace(&jobs);
    let mut canvas = Canvas::new(1.);
    let id = "20000000-0000-4000-8000-000000000005";
    let set = json!({"id":id,"name":"locked.zip","state":"failed","attempts":2,
        "needsPassword":true,"failureKind":"wrongPassword","jobIds":[jobs[5]["id"]]});
    let body = json!({"sets":[set]});
    ui.broadcast("archive.listResult", body.clone());
    canvas.draw(&mut ui);
    let shown = canvas.bitmap.pixels.clone();
    ui.command(&format!("archive.dismiss:{id}"));
    canvas.draw(&mut ui);
    assert!(shown != canvas.bitmap.pixels);
    let dismissed = canvas.bitmap.pixels.clone();
    ui.broadcast("archive.listResult", body);
    canvas.draw(&mut ui);
    assert!(dismissed == canvas.bitmap.pixels);
}

#[test]
fn archive_prompt_opens_inline_then_in_a_sheet() {
    let jobs = main_jobs();
    let mut ui = http_workspace_with_reminder(&jobs, true);
    ui.command("inspector");
    ui.filter("extractions");
    ui.select(jobs[5]["id"].as_str().unwrap());
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let list = canvas.bitmap.pixels.clone();
    ui.command(&format!("password:{}", jobs[5]["id"].as_str().unwrap()));
    canvas.capture(&mut ui, "extract-pwd-bar");
    assert!(
        list != canvas.bitmap.pixels,
        "the inline archive prompt did not open"
    );
    ui.command("archive.more");
    canvas.capture_dialog(&mut ui, "extract-pwd-sheet");
    let sheet = canvas.dialog_content();
    ui.command("archive.close");
    canvas.draw(&mut ui);
    assert!(
        sheet != canvas.dialog_content(),
        "the archive sheet stayed open"
    );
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
