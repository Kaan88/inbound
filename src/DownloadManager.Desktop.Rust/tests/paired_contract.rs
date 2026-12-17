#![cfg(windows)]

// Compile the actual crate-private management and transport modules together,
// without exposing a bridge executable override in the shipped client.
#[path = "../src"]
mod production {
    #[allow(dead_code)]
    pub mod ipc;
}

use inbound_desktop::{add::Add, servers::Servers, updates};
use production::ipc::{Client, Update, bridge};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use uuid::Uuid;

#[test]
fn paired_contract() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/DesktopParity/PairFixture");
    let bin = dir.join("bin/Release/net10.0-windows");
    let exe = env::current_exe().unwrap();
    if bin.is_dir() && exe.parent().unwrap().canonicalize().unwrap() == bin.canonicalize().unwrap()
    {
        let id = Uuid::parse_str(exe.file_stem().unwrap().to_str().unwrap()).unwrap();
        let data = bin.join(id.to_string());
        assert_eq!(
            env::var_os("DOWNLOADMANAGER_DATA").unwrap(),
            data.as_os_str()
        );
        fs::create_dir(data).unwrap();
        exercise();
        return;
    }

    // Run a private copy beside the project-built Host. Set isolation on the
    // child process before any threads start, inherited by every bridge lane.
    assert!(
        Command::new("dotnet")
            .current_dir(&dir)
            .args([
                "build",
                "-c",
                "Release",
                "--nologo",
                "-clp:ErrorsOnly",
                "-p:NuGetAudit=false",
                "-p:RestoreSources=."
            ])
            .status()
            .unwrap()
            .success()
    );
    let id = Uuid::new_v4().to_string();
    let copy = bin.join(format!("{id}.exe"));
    let data = bin.join(&id);
    fs::copy(exe, &copy).unwrap();
    let status = Command::new(&copy)
        .current_dir(&bin)
        .env("DOWNLOADMANAGER_INSTANCE", id)
        .env("DOWNLOADMANAGER_DATA", &data)
        .env("NO_PROXY", "*")
        .env("INBOUND_UPDATE_CHECK", "false")
        .args(["--exact", "paired_contract"])
        .status();
    fs::remove_file(copy).unwrap();
    if data.exists() {
        fs::remove_dir_all(data).unwrap();
    }
    assert!(status.unwrap().success());
}

struct Server(Child, BufReader<ChildStdout>);

impl Server {
    fn command(&mut self, input: &str) -> String {
        writeln!(self.0.stdin.as_mut().unwrap(), "{input}").unwrap();
        let mut address = String::new();
        self.1.read_line(&mut address).unwrap();
        let address = address.trim();
        assert!(
            address
                .strip_prefix("http://127.0.0.1:")
                .and_then(|s| s.strip_suffix('/'))
                .and_then(|s| s.parse::<u16>().ok())
                .is_some()
        );
        address.to_owned()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let status = self.0.wait();
        if !std::thread::panicking() {
            assert!(status.unwrap().success());
        }
    }
}

fn manage(kind: &str, body: Value) -> Value {
    let (tx, rx) = mpsc::channel();
    bridge::manage(kind.to_owned(), body, move |_, result| {
        let _ = tx.send(result);
    });
    rx.recv_timeout(Duration::from_secs(30)).unwrap()
}

fn exercise() {
    let mut child = Command::new("dotnet")
        .arg("PairFixture.dll")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let reader = BufReader::new(child.stdout.take().unwrap());
    let mut server = Server(child, reader);
    let password = Uuid::new_v4().simple().to_string();
    let address = server.command(&password);
    let mut source = String::new();
    server.1.read_line(&mut source).unwrap();
    assert!(source.starts_with("http://127.0.0.1:"));
    let save = |dialog: &mut Servers, secret: &str| {
        dialog.open("server-add");
        assert!(dialog.prefill_pairing("Contract", &address, secret));
        let (kind, probe) = dialog.action("server.test").unwrap();
        assert_eq!(kind, "server.test");
        assert!(probe.get("password").is_none());
        let result = manage(&kind, probe);
        assert!(result["ok"] == true);
        dialog.reply(&kind, &result);
        let (kind, body) = dialog.action("server.save").unwrap();
        assert_eq!(kind, "server.save");
        let result = manage(&kind, body);
        dialog.reply(&kind, &result);
        result
    };
    let mut dialog = Servers::default();
    assert!(manage("server.list", json!({}))["servers"] == json!([]));
    let saved = save(&mut dialog, &password);
    assert!(saved["ok"] == true);
    let listed = manage("server.list", json!({}));
    let row = &listed["servers"][0];
    assert!(row["id"].is_string() && row["id"] == saved["id"]);
    assert!(row["address"] == address && row["pairing"].is_string());
    dialog.load(listed["servers"].as_array().unwrap(), None);
    let (kind, selected) = dialog.action("server.show").unwrap();
    assert_eq!(kind, "server.switch");
    assert_eq!(selected["id"], row["id"]);
    dialog.load(listed["servers"].as_array().unwrap(), row["id"].as_str());
    let target = json!({"id":row["id"],"expectedAddress":address,"expectedPairing":row["pairing"]});
    let (tx, rx) = mpsc::channel();
    let client = Client::connect_target(None, target, move |update| {
        let _ = tx.send(update);
    });
    let next = || rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let Update::Ready { hello, snapshot } = next() else {
        panic!("paired handshake failed")
    };
    assert_eq!(hello["hostKind"], "server");
    assert_eq!(snapshot["jobs"], json!([]));

    dialog.reply("server.hello", &hello);
    let mut draft = Add::default();
    draft.set_managed("Contract");
    draft.update_settings(&snapshot["settings"]);
    draft.set_links(source.trim());
    assert!(draft.action("add.next").is_none());
    assert_eq!(draft.action("add.browse").unwrap().0, "host.pickFolder");
    dialog.open("server-folder");
    let mut action = dialog.take_action().unwrap();
    let mut chosen = None;
    for _ in 0..2 {
        let (kind, body) = dialog.action(&action).unwrap();
        assert_eq!(kind, "folders.browse");
        let request = client.send(&kind, body, true).unwrap();
        let payload = loop {
            match next() {
                Update::Events(_) => continue,
                Update::Reply(msg) => {
                    assert_eq!(msg["replyTo"], request);
                    assert_eq!(msg["type"], "folders.browseResult");
                    assert_eq!(msg["payload"]["ok"], true);
                    break msg["payload"].clone();
                }
                _ => panic!("lost server during folder selection"),
            }
        };
        dialog.reply("folders.browseResult", &payload);
        if payload["path"].as_str().is_some_and(|p| !p.is_empty()) {
            assert!(dialog.action("server.choose").is_none());
            chosen = dialog.take_folder();
            break;
        }
        assert_eq!(payload["folders"].as_array().unwrap().len(), 1);
        action = "server.folder:0".into();
    }
    let chosen = chosen.unwrap();
    draft.reply("host.folderPicked", &json!({"ok":true,"path":chosen}));
    if let Some((kind, body)) = draft.action("add.next") {
        assert_eq!(kind, "folders.space");
        assert_eq!(body["paths"], json!([chosen]));
        let request = client.send(&kind, body, true).unwrap();
        loop {
            match next() {
                Update::Events(_) => continue,
                Update::Reply(msg) => {
                    assert_eq!(msg["replyTo"], request);
                    assert_eq!(msg["type"], "folders.spaceResult");
                    draft.reply("folders.spaceResult", &msg["payload"]);
                    break;
                }
                _ => panic!("lost server during free space check"),
            }
        }
    }
    let (kind, body) = draft.action("add.later").unwrap();
    assert_eq!(kind, "job.add");
    assert_eq!(body["destinationDirectory"], chosen);
    let add = client.send(&kind, body, true).unwrap();
    let (mut reply, mut event) = (None, None);
    while reply.is_none() || event.is_none() {
        match next() {
            Update::Reply(msg) => {
                assert_eq!(msg["replyTo"], add);
                assert_eq!(msg["type"], "job.addResult");
                assert_eq!(msg["payload"]["accepted"], true);
                draft.reply("job.addResult", &msg["payload"]);
                reply = Some(msg["payload"]["job"]["id"].as_str().unwrap().to_owned());
            }
            Update::Events(batch) => {
                for msg in batch {
                    if msg["type"] == "job.event" {
                        event = Some(msg["payload"]["job"]["id"].as_str().unwrap().to_owned());
                    }
                }
            }
            _ => panic!("lost paired connection during add"),
        }
    }
    assert_eq!(reply, event);
    assert!(draft.complete());
    let id = reply.unwrap();
    let check = |snapshot: &Value| {
        let jobs = snapshot["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["id"], id);
        assert_eq!(jobs[0]["state"], "queued");
        assert_eq!(jobs[0]["receivedBytes"], 0);
    };
    let mut restart = |command| {
        assert_eq!(server.command(command), address);
        loop {
            match next() {
                Update::Events(_) => continue,
                Update::Retire(ack) => {
                    assert!(client.send("jobs.query", json!({}), false).is_none());
                    ack.send(()).unwrap();
                    client.retry();
                    break;
                }
                _ => panic!("expected session retirement"),
            }
        }
    };
    restart("restart");
    let Update::Ready { snapshot, .. } = next() else {
        panic!("reconnect failed")
    };
    check(&snapshot);
    let query = client.send("jobs.query", json!({}), false).unwrap();
    loop {
        match next() {
            Update::Events(_) => continue,
            Update::Reply(msg) => {
                assert_eq!(msg["replyTo"], query);
                assert_eq!(msg["type"], "jobs.snapshot");
                check(&msg["payload"]);
                break;
            }
            _ => panic!("query failed after reconnect"),
        }
    }
    let mut queues = inbound_desktop::queues::Queues::default();
    queues.open(
        "queues",
        &hello,
        &snapshot["settings"],
        snapshot["jobs"].as_array().unwrap(),
    );
    let (kind, body) = queues.action("queue.start:0").unwrap();
    assert_eq!(kind, "queue.action");
    assert_eq!(body["queueId"], snapshot["jobs"][0]["queueId"]);
    assert!(body["expectedQueueGeneration"].is_string());
    let resume = client.send(&kind, body, false).unwrap();
    let (mut resumed, mut completed) = (false, false);
    while !resumed || !completed {
        match next() {
            Update::Reply(msg) => {
                assert_eq!(msg["replyTo"], resume);
                assert_eq!(msg["type"], "settings.result");
                assert_eq!(msg["payload"]["ok"], true);
                queues.reply("settings.result", &msg["payload"]);
                resumed = true;
            }
            Update::Events(batch) => {
                for msg in batch.iter().filter(|msg| msg["type"] == "job.event") {
                    let job = &msg["payload"]["job"];
                    assert_eq!(job["id"], id);
                    assert_ne!(job["state"], "failed");
                    if job["state"] == "completed" {
                        assert_eq!(job["receivedBytes"], 262144);
                        assert_eq!(job["fileName"], "paired.bin");
                        completed = true;
                    }
                }
            }
            _ => panic!("lost server during paired transfer"),
        }
    }
    // The fixture verifies the hash in its own root before revoking access.
    restart("revoke");
    assert!(matches!(next(), Update::PairingEnded));
    assert!(client.send("jobs.query", json!({}), false).is_none());
    // Last: a wrong password starts the server's per-address sign-in cooldown.
    assert!(save(&mut Servers::default(), "wrong-password")["ok"] == false);
    assert!(manage("server.list", json!({}))["servers"] == listed["servers"]);
}
