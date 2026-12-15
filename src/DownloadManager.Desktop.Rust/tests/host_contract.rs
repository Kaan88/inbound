#![cfg(windows)]

use inbound_desktop::ipc::{Client, Update};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Fixture(Child);

impl Fixture {
    fn start() -> (Self, String, String, String) {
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
        (fixture, pipe, origin, parts.next().unwrap().to_owned())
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

#[test]
fn both_pipes_round_trip_and_reconnect_to_runtime() {
    let (mut fixture, path, origin, hash) = Fixture::start();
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
            Update::PairingEnded => panic!("unexpected remote pairing result on local pipe"),
            Update::Retire(ack) => {
                offline = true;
                ack.send(()).unwrap();
            }
            Update::Activate(..) | Update::LocalOptions(..) | Update::ExitResult(_) => {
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
    use sha2::{Digest, Sha256};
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
}
