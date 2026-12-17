#![cfg(windows)]

use inbound_desktop::ipc::{Client, Update};
use inbound_desktop::provider::Provider;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Fixture(Child);

impl Fixture {
    fn start() -> (Self, String, String, String, String) {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/DesktopParity/HostFixture");
        let build = Command::new("dotnet")
            .current_dir(&dir)
            .args(["build", "-c", "Release", "--nologo", "-clp:ErrorsOnly"])
            .status()
            .expect("requires the .NET 10 SDK");
        assert!(build.success());
        let mut fixture = Self(
            Command::new("dotnet")
                .current_dir(dir)
                .arg("bin/Release/net10.0-windows/HostFixture.dll")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut name = String::new();
        BufReader::new(fixture.0.stdout.as_mut().unwrap())
            .read_line(&mut name)
            .unwrap();
        assert!(
            name.starts_with("DownloadManager-"),
            "fixture did not start"
        );
        let mut parts = name.split_whitespace();
        let pipe = format!(r"\\.\pipe\{}", parts.next().unwrap());
        let origin = parts.next().unwrap().to_owned();
        assert!(origin.starts_with("http://127.0.0.1:"));
        let hash = parts.next().unwrap().to_owned();
        let selected_hash = parts.next().unwrap().to_owned();
        (fixture, pipe, origin, hash, selected_hash)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Closing stdin lets the peer shut down Runtime and delete its private tree even on panic.
        drop(self.0.stdin.take());
        let status = self.0.wait();
        if !std::thread::panicking() {
            assert!(status.unwrap().success(), "fixture shutdown failed");
        }
    }
}

fn check_job(job: &Value) {
    assert_eq!(job["fileName"], "contract.bin");
    assert_eq!(job["startMode"], "later");
    assert_eq!(job["state"], "queued");
    assert_eq!(job["receivedBytes"], 0);
}

fn check_snapshot(snapshot: &Value, id: &str) {
    let jobs = snapshot["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["id"], id);
    check_job(&jobs[0]);
}

fn check_provider(
    fixture: &mut Fixture,
    client: &Client,
    hello: &Value,
    next: impl Fn() -> Update,
    selected_hash: &str,
) {
    let round_trip = |(kind, body): (String, Value), expected: &str, ok: bool| {
        let id = client.send(&kind, body, true).unwrap();
        loop {
            match next() {
                Update::Events(_) => continue,
                Update::Reply(msg) => {
                    assert_eq!(msg["replyTo"], id);
                    assert_eq!(msg["type"], expected);
                    assert_eq!(msg["payload"]["ok"], ok, "{}", msg["payload"]["error"]);
                    break msg["payload"].clone();
                }
                _ => panic!("connection lost during {kind}"),
            }
        }
    };
    let exchange = |request, expected: &str| round_trip(request, expected, true);
    let mut provider = Provider::default();
    let open_catalog = |provider: &mut Provider, jobs: &[Value]| {
        let account = exchange(
            provider.open("torbox", hello, jobs).unwrap(),
            "remote.account.result",
        );
        provider.reply("remote.account.result", &account);
        let catalog = exchange(
            provider.action("provider.next").unwrap(),
            "remote.item.result",
        );
        provider.reply("remote.item.result", &catalog);
        assert!(provider.action("provider.row:0").is_none());
        catalog
    };
    let catalog = open_catalog(&mut provider, &[]);
    let item = &catalog["items"][0];
    assert_eq!(item["name"], "Contract");
    assert_eq!(item["files"].as_array().unwrap().len(), 2);

    // Tree order: Contract folder, first.bin, second.bin.
    for action in ["provider.none", "provider.tick:2"] {
        assert!(provider.action(action).is_none());
    }
    let request = provider.action("provider.selected").unwrap();
    assert_eq!(request.0, "remote.add");
    assert_eq!(request.1["itemId"], item["itemId"]);
    assert_eq!(request.1["selection"], "chosen");
    assert_eq!(request.1["fileIds"], json!(["73"]));
    let result = exchange(request, "remote.addResult");
    provider.reply("remote.addResult", &result);
    let added = provider.take_added().unwrap();
    assert!(!provider.visible());
    assert_eq!(result["job"]["id"], added.job_id);

    let list = exchange(("remote.list".into(), json!({})), "remote.listResult");
    let jobs = list["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(job["id"], added.job_id);
    assert_eq!(job["itemId"], item["itemId"]);
    assert_eq!(job["selectionMode"], "chosen");
    assert_eq!(job["selectedFileIds"], json!(["73"]));
    assert_eq!(job["state"], "waiting");

    writeln!(fixture.0.stdin.as_mut().unwrap(), "tick").unwrap();
    let child = 'completed: loop {
        let Update::Events(events) = next() else {
            panic!("unexpected update during provider transfer");
        };
        for event in events {
            let payload = &event["payload"];
            if event["type"] == "job.event" {
                assert_eq!(payload["job"]["fileName"], "second.bin");
                assert_ne!(payload["eventType"], "failed");
                if payload["eventType"] == "completed" {
                    break 'completed payload["job"].clone();
                }
            }
        }
    };
    let path = Path::new(child["finalFilePath"].as_str().unwrap());
    assert!(path.ends_with("Contract/second.bin"));
    assert!(!path.with_file_name("first.bin").try_exists().unwrap());
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes.len(), 2048);
    assert_eq!(format!("{:X}", Sha256::digest(&bytes)), selected_hash);

    let list_jobs = || exchange(("remote.list".into(), json!({})), "remote.listResult");
    let started = list_jobs();
    let current = &started["jobs"][0];
    assert_eq!(current["id"], added.job_id);
    assert_eq!(current["state"], "localStarted");
    assert_eq!(current["selectedFileIds"], json!(["73"]));

    // Local transfers are managed from the catalog, not the waiting menu.
    open_catalog(&mut provider, started["jobs"].as_array().unwrap());
    for fresh in [false, true] {
        assert!(provider.action("provider.delete").is_none());
        let mut delete = provider.action("provider.confirm").unwrap();
        assert_eq!(delete.0, "remote.deleteRemote");
        assert_eq!(delete.1["jobId"], added.job_id);
        assert_eq!(delete.1["expectedItemId"], item["itemId"]);
        if !fresh {
            delete.1["expectedItemId"] = json!("9999999");
        }
        let result = round_trip(delete, "remote.actionResult", fresh);
        provider.reply("remote.actionResult", &result);
        let remaining = list_jobs();
        if fresh {
            assert_eq!(remaining["jobs"], json!([]));
        } else {
            assert_eq!(remaining["jobs"][0]["itemId"], item["itemId"]);
        }
        assert!(path.is_file());
    }
    exchange(
        (
            "job.remove".into(),
            json!({"jobIds":[child["id"]],"deleteFile":true,
                "expectedJobs":[{"jobId":child["id"],"fileName":"second.bin","finalFilePath":path}]}),
        ),
        "job.actionResult",
    );
    assert!(!path.try_exists().unwrap());
}

#[test]
fn both_pipes_round_trip_and_reconnect_to_runtime() {
    let (mut fixture, path, origin, hash, selected_hash) = Fixture::start();
    let (tx, rx) = mpsc::channel();
    let client = Client::connect(path, move |update| {
        let _ = tx.send(update);
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let next = || {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
    };
    let Update::Ready { hello, snapshot } = next() else {
        panic!("expected initial handshake");
    };
    assert_eq!(hello["hostKind"], "windows");
    assert_eq!(hello["protocolVersion"], 1);
    assert_eq!(snapshot["jobs"], json!([]));

    assert!(
        hello["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "meetingLimit")
    );
    for (revision, enabled) in [(0, true), (1, false)] {
        let request = client
            .send(
                "speed.meeting",
                json!({"enabled":enabled,"expectedRevision":revision}),
                false,
            )
            .unwrap();
        let (mut replied, mut pushed) = (false, false);
        while !replied || !pushed {
            match next() {
                Update::Reply(msg) => {
                    assert_eq!(msg["replyTo"], request);
                    assert_eq!(msg["type"], "speed.meetingState");
                    assert_eq!(msg["payload"]["ok"], true);
                    assert_eq!(msg["payload"]["enabled"], enabled);
                    assert_eq!(msg["payload"]["untilUtc"].is_string(), enabled);
                    replied = true;
                }
                Update::Events(batch) => {
                    for msg in batch {
                        if msg["type"] == "speed.meetingState" {
                            assert_eq!(msg["payload"]["revision"], revision + 1);
                            assert_eq!(msg["payload"]["enabled"], enabled);
                            pushed = true;
                        }
                    }
                }
                _ => panic!("disconnected during meeting mode change"),
            }
        }
    }

    // The eventless second pipe replies to the add; the main pipe receives its broadcast.
    let add = client
        .send(
            "job.add",
            json!({"url":"http://127.0.0.1:9/contract.bin", "startMode":"later"}),
            true,
        )
        .unwrap();
    let (mut reply_id, mut event_id) = (None, None);
    while reply_id.is_none() || event_id.is_none() {
        match next() {
            Update::Reply(msg) => {
                assert_eq!(msg["replyTo"], add);
                assert_eq!(msg["type"], "job.addResult");
                assert_eq!(msg["payload"]["accepted"], true, "{msg}");
                let job = &msg["payload"]["job"];
                check_job(job);
                reply_id = Some(job["id"].as_str().unwrap().to_owned());
            }
            Update::Events(batch) => {
                for msg in batch {
                    assert_ne!(msg["type"], "jobs.snapshot");
                    if msg["type"] == "job.event" {
                        let job = &msg["payload"]["job"];
                        check_job(job);
                        event_id = Some(job["id"].as_str().unwrap().to_owned());
                    }
                }
            }
            _ => panic!("connection lost during add"),
        }
    }
    assert_eq!(reply_id, event_id);
    let id = reply_id.unwrap();
    assert!(
        hello["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "queueMoveNext")
    );
    let queue = &snapshot["settings"]["queues"][0];
    for (expected, restore, ok, after) in [
        (json!([]), None, true, json!([id])),
        (json!([]), Some(-1), false, json!([id])),
        (json!([id]), Some(-1), true, json!([])),
    ] {
        let request = client.send("queue.action", json!({
            "action":"moveNext","queueId":queue["id"],"expectedQueueGeneration":queue["generation"],
            "nextJobId":id,"jobOrder":expected,"restoreIndex":restore
        }), false).unwrap();
        loop {
            match next() {
                Update::Events(_) => continue,
                Update::Reply(msg) => {
                    assert_eq!(msg["replyTo"], request);
                    assert_eq!(msg["type"], "settings.result");
                    assert_eq!(msg["payload"]["ok"], ok, "{msg}");
                    assert_eq!(msg["payload"]["settings"]["queues"][0]["jobOrder"], after);
                    break;
                }
                _ => panic!("disconnected during queue promotion"),
            }
        }
    }
    let query = client.send("jobs.query", json!({}), false).unwrap();
    loop {
        match next() {
            Update::Reply(msg) => {
                assert_eq!(msg["replyTo"], query);
                assert_eq!(msg["type"], "jobs.snapshot");
                check_snapshot(&msg["payload"], &id);
                break;
            }
            Update::Events(_) => continue,
            _ => panic!("connection lost during query"),
        }
    }

    writeln!(fixture.0.stdin.as_mut().unwrap(), "restart").unwrap();
    let mut offline = false;
    loop {
        match next() {
            Update::Offline => offline = true,
            #[cfg(windows)]
            Update::Floating(..) => panic!("unexpected floating event on local pipe"),
            Update::FileIconsReady => panic!("unexpected UI event on local pipe"),
            Update::PairingEnded => panic!("unexpected remote pairing result on local pipe"),
            Update::Retire(ack) => {
                offline = true;
                ack.send(()).unwrap();
            }
            Update::Activate(..)
            | Update::LocalHostExiting
            | Update::LocalOptions(..)
            | Update::ExitResult(_) => {
                panic!("unexpected UI activation")
            }
            Update::Ready { snapshot, .. } => {
                assert!(offline, "expected disconnect before reconnect");
                check_snapshot(&snapshot, &id);
                break;
            }
            Update::Events(_) => continue,
            Update::Reply(msg) => panic!("unexpected replay: {msg}"),
            Update::Scoped(..) | Update::Management(..) => panic!("unexpected server switch"),
        }
    }

    // The live engine must publish the exact bytes before a reviewed removal.
    let add = client
        .send(
            "job.add",
            json!({"url":format!("{origin}/file/verified.bin?size=262144&seed=12"),
        "expectedSha256":hash,"quietWindows":true}),
            true,
        )
        .unwrap();
    let mut accepted = None;
    let mut completed = None;
    while accepted.is_none() || completed.is_none() {
        match next() {
            Update::Reply(msg) if msg["replyTo"] == add => {
                assert_eq!(msg["payload"]["accepted"], true, "{msg}");
                accepted = Some(msg["payload"]["job"]["id"].clone());
            }
            Update::Events(events) => {
                for msg in events {
                    let payload = &msg["payload"];
                    assert_ne!(payload["eventType"], "failed", "{payload}");
                    if payload["eventType"] == "completed" {
                        completed = Some(payload["job"].clone());
                    }
                }
            }
            _ => panic!("unexpected update during loopback transfer"),
        }
    }
    let job = completed.unwrap();
    assert_eq!(job["id"], accepted.unwrap());
    assert_eq!(job["fileName"], "verified.bin");
    let path = Path::new(job["finalFilePath"].as_str().unwrap());
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes.len(), 262144);
    assert_eq!(format!("{:X}", Sha256::digest(&bytes)), hash);
    for valid in [false, true] {
        let name = if valid { "verified.bin" } else { "stale.bin" };
        let id = client
            .send(
                "job.remove",
                json!({"jobIds":[job["id"]],"deleteFile":true,
            "expectedJobs":[{"jobId":job["id"],"fileName":name,"finalFilePath":path}]}),
                false,
            )
            .unwrap();
        loop {
            match next() {
                Update::Events(_) => continue,
                Update::Reply(msg) => {
                    assert_eq!(msg["replyTo"], id);
                    assert_eq!(msg["type"], "job.actionResult");
                    assert_eq!(msg["payload"]["ok"], valid, "{msg}");
                    break;
                }
                _ => panic!("disconnected during guarded removal"),
            }
        }
        assert_eq!(path.try_exists().unwrap(), !valid);
    }
    check_provider(&mut fixture, &client, &hello, next, &selected_hash);
}
