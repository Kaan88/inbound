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
    fn start() -> (Self, String) {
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
        (fixture, format!(r"\\.\pipe\{}", name.trim()))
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
    let (mut fixture, path) = Fixture::start();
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
}
