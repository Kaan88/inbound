#![cfg(windows)]

use inbound_desktop::ipc::{Client, Update};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::mpsc::{self, UnboundedReceiver},
    time::{Duration, interval, timeout},
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(10);
const A: &str = "00000000-0000-4000-8000-000000000001";
const B: &str = "00000000-0000-4000-8000-000000000002";

fn listen(path: &str) -> NamedPipeServer {
    ServerOptions::new()
        .first_pipe_instance(true)
        .create(path)
        .unwrap()
}

// Independent wire implementation of Protocol.cs, including its byte count, not character count.
fn message(kind: &str, payload: Value) -> Value {
    json!({"v": 1, "type": kind, "id": Uuid::new_v4().simple().to_string(), "payload": payload})
}

async fn write(pipe: &mut NamedPipeServer, frame: &Value) {
    let data = serde_json::to_vec(frame).unwrap();
    pipe.write_u32_le(data.len() as u32).await.unwrap();
    pipe.write_all(&data).await.unwrap();
}

async fn read(pipe: &mut NamedPipeServer, kind: &str) -> Value {
    let len = pipe.read_u32_le().await.unwrap();
    assert!((1..=8 * 1024 * 1024).contains(&len));
    let mut data = vec![0; len as usize];
    pipe.read_exact(&mut data).await.unwrap();
    let frame: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(frame["v"], 1);
    assert_eq!(frame["type"], kind);
    assert!(!frame["id"].as_str().unwrap().is_empty());
    frame
}

fn hello(version: &str) -> Value {
    message(
        "server.hello",
        json!({"protocolVersion": 1, "hostVersion": version}),
    )
}

fn job(id: &str, bytes: u64) -> Value {
    json!({"id": id, "fileName": format!("İndirme-{id}.zip"), "receivedBytes": bytes})
}

async fn snapshot(
    pipe: &mut NamedPipeServer,
    commands: &mut NamedPipeServer,
    updates: &mut UnboundedReceiver<Update>,
    version: &str,
    jobs: Value,
) {
    let payload = json!({"jobs": jobs, "settings": {}, "status": {}});
    write(pipe, &message("jobs.snapshot", payload.clone())).await;
    commands.connect().await.unwrap();
    let request = read(commands, "client.hello").await;
    assert_eq!(request["payload"]["snapshot"], false);
    assert_eq!(request["payload"]["events"], false);
    write(commands, &hello(version)).await;
    let Some(Update::Ready {
        hello: actual,
        snapshot,
    }) = updates.recv().await
    else {
        panic!("expected Ready for host {version}");
    };
    assert_eq!(actual, hello(version)["payload"]);
    assert_eq!(snapshot, payload);
}

struct Session {
    path: String,
    main: NamedPipeServer,
    commands: NamedPipeServer,
    client: Client,
    updates: UnboundedReceiver<Update>,
}

async fn start(jobs: Value) -> Session {
    let path = format!(r"\\.\pipe\Inbound-test-{}", Uuid::new_v4());
    let mut main = listen(&path);
    let mut commands = listen(&format!("{path}-hello"));
    let (tx, mut updates) = mpsc::unbounded_channel();
    let client = Client::connect(path.clone(), move |update| {
        let _ = tx.send(update);
    });
    main.connect().await.unwrap();
    write(&mut main, &hello("1.0.0")).await;
    snapshot(&mut main, &mut commands, &mut updates, "1.0.0", jobs).await;
    Session {
        path,
        main,
        commands,
        client,
        updates,
    }
}

#[tokio::test]
async fn both_command_lanes_preserve_reply_correlation() {
    timeout(WAIT, async {
        let mut s = start(json!([job(A, 0)])).await;
        let payload = json!({"jobId": A});
        let slow = s.client.send("job.reveal", payload.clone(), true).unwrap();
        let fast = s.client.send("job.reveal", payload.clone(), false).unwrap();
        assert_ne!(slow, fast);
        // The main request must complete even with the slow reply outstanding.
        for (pipe, id) in [(&mut s.main, fast), (&mut s.commands, slow)] {
            let command = read(pipe, "job.reveal").await;
            assert_eq!(command["id"], id);
            assert_eq!(command["payload"], payload);
            let mut reply = message("host.actionResult", json!({"ok": true}));
            reply["replyTo"] = command["id"].clone();
            write(pipe, &reply).await;
            let Some(Update::Reply(actual)) = s.updates.recv().await else {
                panic!("expected command reply");
            };
            assert_eq!(actual, reply);
        }
    })
    .await
    .expect("command handshake or reply timed out");
}

#[tokio::test]
async fn coalesces_100_events_per_second_without_losing_either_jobs_latest_progress() {
    timeout(WAIT, async {
        let mut s = start(json!([job(A, 0), job(B, 0)])).await;
        let mut ticks = interval(Duration::from_millis(10));
        let mut sent = Vec::new();
        for n in 1..=100 {
            ticks.tick().await;
            let id = if n % 2 == 1 { A } else { B };
            let event = message(
                "job.event",
                json!({"eventType": "progress", "job": job(id, n)}),
            );
            write(&mut s.main, &event).await;
            sent.push(event);
        }

        let mut latest = [0, 0];
        let mut callbacks = 0;
        while latest != [99, 100] {
            let Some(Update::Events(batch)) = s.updates.recv().await else {
                panic!("expected progress events");
            };
            assert!((1..=2).contains(&batch.len()));
            let mut seen = [false; 2];
            callbacks += 1;
            for event in batch {
                let n = event["payload"]["job"]["receivedBytes"].as_u64().unwrap() as usize;
                assert_eq!(event, sent[n - 1]);
                assert!(!seen[(n - 1) % 2], "duplicate job in batch");
                seen[(n - 1) % 2] = true;
                let previous = &mut latest[(n - 1) % 2];
                assert!(n > *previous, "stale progress: {event}");
                *previous = n;
            }
        }
        assert!(
            (2..=25).contains(&callbacks),
            "{callbacks} progress callbacks"
        );
    })
    .await
    .expect("latest progress was never delivered");
}

#[tokio::test]
async fn reconnect_publishes_no_replacement_jobs_until_fresh_snapshot() {
    timeout(WAIT, async {
        let mut s = start(json!([job(A, 42)])).await;
        drop(s.main);
        let Some(Update::Retire(ack)) = s.updates.recv().await else {
            panic!("missing retirement barrier")
        };
        assert!(
            s.client
                .send("job.reveal", json!({"jobId": A}), false)
                .is_none()
        );
        drop(s.commands);

        // Windows can retain the old instance while cancelled overlapped reads
        // finish. The replacement Host can create another instance of this
        // test's unique pipe without claiming first-instance exclusivity.
        let mut replacement = ServerOptions::new().create(&s.path).unwrap();
        // Even a forced retry must wait for the UI to consume earlier replies.
        s.client.retry();
        assert!(
            timeout(Duration::from_millis(150), replacement.connect())
                .await
                .is_err()
        );
        assert!(s.client.send("settings.update", json!({}), true).is_none());
        ack.send(()).unwrap();
        let mut commands = ServerOptions::new()
            .create(format!("{}-hello", s.path))
            .unwrap();
        replacement.connect().await.unwrap();
        write(&mut replacement, &hello("2.0.0")).await;
        // Offline carries no list. Neither an empty Ready nor a replay of A may
        // overwrite the last visible jobs while the new host prepares its snapshot.
        assert!(
            timeout(Duration::from_millis(200), s.updates.recv())
                .await
                .is_err(),
            "published an update before the replacement snapshot"
        );
        snapshot(
            &mut replacement,
            &mut commands,
            &mut s.updates,
            "2.0.0",
            json!([job(B, 7)]),
        )
        .await;
    })
    .await
    .expect("main pipe did not reconnect");
}
