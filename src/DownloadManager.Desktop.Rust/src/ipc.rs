//! The UI receives snapshots, batches of broadcast envelopes and individual replies.
//! Dropping a connection invalidates both command queues; never replay writes.
use serde_json::{Value, json};
#[cfg(windows)]
use sha2::{Digest, Sha256};
use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    time::{sleep, timeout},
};
use uuid::Uuid;

pub(crate) mod bridge;
#[cfg(windows)]
mod owner;
#[cfg(unix)]
pub(crate) mod unix;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingAction {
    Pin,
    Locate,
    Close,
    Primary,
    #[cfg(unix)]
    PrimaryAt(u64),
    Redraw,
}

pub enum Update {
    Floating(uuid::Uuid, FloatingAction),
    FileIconsReady,
    /// A replacement transport cannot publish its command queues before the UI
    /// has invalidated this session's request IDs, including delayed GETs.
    Retire(tokio::sync::oneshot::Sender<()>),
    Activate(usize, Option<Box<dyn FnOnce() + Send>>),
    LocalOptions(u64, u64, Box<Update>),
    ExitResult(bool),
    LocalHostExiting,
    Scoped(u64, Box<Update>),
    Management(u64, String, Value),
    Ready {
        hello: Value,
        snapshot: Value,
    },
    Events(Vec<Value>),
    Reply(Value),
    Offline,
    PairingEnded,
}

#[cfg(unix)]
pub fn local_pipe() -> io::Result<String> {
    unix::path()
}
fn hello_path(path: &str) -> String {
    #[cfg(unix)]
    {
        format!("{}-hello.sock", path.strip_suffix(".sock").unwrap_or(path))
    }
    #[cfg(windows)]
    {
        format!("{path}-hello")
    }
}
#[cfg(unix)]
use unix::open;
#[cfg(windows)]
async fn open(path: &str) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    let pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(path)?;
    owner::verify(&pipe)?;
    Ok(pipe)
}
#[cfg(windows)]
pub fn local_pipe() -> io::Result<String> {
    let var = |k| std::env::var(k).map_err(|_| io::ErrorKind::NotFound);
    let mut name = format!("{}\\{}", var("USERDOMAIN")?, var("USERNAME")?);
    if let (Ok(instance), Ok(data)) = (var("DOWNLOADMANAGER_INSTANCE"), var("DOWNLOADMANAGER_DATA"))
        && !instance.trim().is_empty()
        && !data.trim().is_empty()
    {
        name.push_str("\nInstance:");
        name.push_str(instance.trim());
    }
    let hash = Sha256::digest(name.as_bytes());
    Ok(format!(
        r"\\.\pipe\DownloadManager-{:016x}",
        u64::from_be_bytes(hash[..8].try_into().unwrap())
    ))
}

const MAX: usize = 8 * 1024 * 1024;
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

async fn read(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Value> {
    let len = r.read_u32_le().await? as usize;
    if !(1..=MAX).contains(&len) {
        return Err(invalid());
    }
    let mut buffer = vec![0; len];
    r.read_exact(&mut buffer).await?;
    let msg: Value = serde_json::from_slice(&buffer).map_err(|_| invalid())?;
    if msg["v"] != 1 || !msg["type"].is_string() {
        return Err(invalid());
    }
    Ok(msg)
}

async fn write(w: &mut (impl AsyncWrite + Unpin), msg: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(msg).map_err(|_| invalid())?;
    if bytes.len() > MAX {
        return Err(invalid());
    }
    w.write_u32_le(bytes.len() as u32).await?;
    w.write_all(&bytes).await
}

type Queues = Arc<Mutex<Option<[mpsc::Sender<Value>; 2]>>>;
pub struct Client {
    queues: Queues,
    retry: Arc<tokio::sync::Notify>,
    _stop: tokio::sync::oneshot::Sender<()>,
}

fn request(kind: &str, payload: Value) -> Value {
    json!({"v":1,"id":Uuid::new_v4().simple().to_string(),"type":kind,"payload":payload})
}

impl Client {
    pub fn retry(&self) {
        self.retry.notify_one();
    }
    pub fn send(&self, kind: &str, payload: Value, slow: bool) -> Option<String> {
        let msg = request(kind, payload);
        let id = msg["id"].as_str()?.to_owned();
        self.queues.lock().ok()?.as_ref()?[slow as usize]
            .try_send(msg)
            .ok()?;
        Some(id)
    }

    pub fn connect(path: String, notify: impl Fn(Update) + Send + Sync + 'static) -> Self {
        Self::connect_target(Some(path), Value::Null, notify)
    }
    pub(crate) fn connect_target(
        path: Option<String>,
        target: Value,
        notify: impl Fn(Update) + Send + Sync + 'static,
    ) -> Self {
        let queues: Queues = Arc::default();
        let shared = queues.clone();
        let retry = Arc::new(tokio::sync::Notify::new());
        let wake = retry.clone();
        let (stop, end) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                notify(Update::Offline);
                return;
            };
            rt.block_on(async {
                let run = async {
                    let mut delay = 1;
                    loop {
                        if let Some(path) = path.as_ref() {
                            let _ = session(path, &shared, &notify).await;
                        } else {
                            if let Err(e) = bridge::session(&target, &shared, &notify).await
                                && e.get_ref()
                                    .and_then(|inner| inner.downcast_ref::<PairingEnded>())
                                    .is_some()
                            {
                                notify(Update::PairingEnded);
                                wake.notified().await;
                                continue;
                            }
                        }
                        if shared.lock().unwrap().take().is_some() {
                            delay = 1;
                            let (ack, retired) = tokio::sync::oneshot::channel();
                            notify(Update::Retire(ack));
                            if retired.await.is_err() {
                                return;
                            }
                        } else if delay == 1 {
                            notify(Update::Offline)
                        }
                        if path.is_none() {
                            wake.notified().await;
                            continue;
                        }
                        tokio::select! {
                            _ = wake.notified() => delay = 1,
                            _ = sleep(Duration::from_secs(delay)) => delay = (delay * 2).min(30),
                        }
                    }
                };
                tokio::select! { _=end=>{}, _=run=>{} }
            });
        });
        Self {
            queues,
            retry,
            _stop: stop,
        }
    }
}

// Exit always targets this PC, including when the workspace shows a server.
// Use a single verified, event-free connection. Never retry shutdown.
pub(crate) fn exit_local(notify: impl Fn(Update) + Send + 'static) -> io::Result<()> {
    let path = local_pipe()?;
    std::thread::Builder::new()
        .name("exit-local".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .and_then(|rt| {
                    rt.block_on(async {
                        timeout(Duration::from_secs(5), async {
                            let mut pipe = open(&hello_path(&path)).await?;
                            shutdown(&mut pipe).await
                        })
                        .await?
                    })
                });
            notify(Update::ExitResult(result.is_ok()));
        })?;
    Ok(())
}

async fn shutdown(pipe: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> io::Result<()> {
    write(
        pipe,
        &request("client.hello", json!({"events":false,"snapshot":false})),
    )
    .await?;
    if read(pipe).await?["type"] != "server.hello" {
        return Err(invalid());
    }
    let command = request("host.shutdown", json!({}));
    write(pipe, &command).await?;
    let reply = read(pipe).await?;
    if reply["replyTo"] != command["id"]
        || reply["type"] != "host.actionResult"
        || reply["payload"]["ok"] != true
    {
        return Err(invalid());
    }
    Ok(())
}

#[tokio::test]
async fn exit_requires_a_correlated_local_acknowledgement() {
    for valid in [false, true] {
        let (mut ui, mut peer) = tokio::io::duplex(4096);
        let mock = async {
            assert_eq!(
                read(&mut peer).await.unwrap()["payload"],
                json!({"events":false,"snapshot":false})
            );
            write(&mut peer, &request("server.hello", json!({})))
                .await
                .unwrap();
            let command = read(&mut peer).await.unwrap();
            assert_eq!(command["type"], "host.shutdown");
            let id = if valid {
                command["id"].clone()
            } else {
                json!("other")
            };
            write(
                &mut peer,
                &json!({"v":1,"type":"host.actionResult","replyTo":id,"payload":{"ok":true}}),
            )
            .await
            .unwrap();
        };
        let (result, ()) = tokio::join!(shutdown(&mut ui), mock);
        assert_eq!(result.is_ok(), valid);
    }
}

async fn local_frame(
    stream: &mut (impl AsyncRead + Unpin),
    notify: &impl Fn(Update),
) -> io::Result<Value> {
    let frame = read(stream).await?;
    if frame["type"] == "host.exiting" {
        notify(Update::LocalHostExiting);
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    Ok(frame)
}

async fn session(path: &str, queues: &Queues, notify: &impl Fn(Update)) -> io::Result<()> {
    let (main, slow, hello, snapshot) = timeout(Duration::from_secs(10), async {
        let mut main = open(path).await?;
        let hello = local_frame(&mut main, notify).await?;
        if hello["type"] != "server.hello" {
            return Err(invalid());
        }
        let snapshot = local_frame(&mut main, notify).await?;
        if snapshot["type"] != "jobs.snapshot" || !snapshot["payload"]["jobs"].is_array() {
            return Err(invalid());
        }
        let mut slow = open(&hello_path(path)).await?;
        write(
            &mut slow,
            &request("client.hello", json!({"events":false,"snapshot":false})),
        )
        .await?;
        if local_frame(&mut slow, notify).await?["type"] != "server.hello" {
            return Err(invalid());
        }
        Ok((main, slow, hello, snapshot))
    })
    .await??;
    let (tx, rx) = mpsc::channel(64);
    let (other_tx, other_rx) = mpsc::channel(32);
    *queues.lock().unwrap() = Some([tx, other_tx]);
    notify(Update::Ready {
        hello: hello["payload"].clone(),
        snapshot: snapshot["payload"].clone(),
    });
    let (halt, stop) = tokio::sync::oneshot::channel();
    let mut rx = rx;
    let primary = drive_until(main, &mut rx, notify, Duration::from_secs(60), stop);
    tokio::pin!(primary);
    tokio::select! {
        biased;
        result=&mut primary=>result,
        result=drive(slow,other_rx,notify)=>{
            // The Host closes both lanes after its last notification. Give
            // the primary reader one bounded chance to deliver the final event.
            let _=halt.send(());
            let _=timeout(Duration::from_millis(250), &mut primary).await;
            result
        },
    }
}

// A read is not cancellation safe. Keep it pinned across flush timers and
// keep the writer independent, including while a partial header is buffered.
async fn drive(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    mut rx: mpsc::Receiver<Value>,
    notify: &impl Fn(Update),
) -> io::Result<()> {
    drive_with_deadline(stream, &mut rx, notify, Duration::from_secs(60)).await
}

#[derive(Debug)]
struct PairingEnded;
impl std::fmt::Display for PairingEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pairing ended")
    }
}
impl std::error::Error for PairingEnded {}

fn request_timeout(msg: &Value, limit: Duration) -> Duration {
    match msg["type"].as_str() {
        // The Host replies after transfer, hashing or staging. Match the
        // previous desktop's half-hour download budget for both steps.
        Some("update.download" | "update.install" | "job.update" | "job.remove") => {
            Duration::from_secs(30 * 60)
        }
        // A device piece alone can take two minutes on the Host.
        Some("sites.device.read" | "sites.device.write") => Duration::from_secs(150),
        Some("host.pickFolder") => Duration::from_secs(600),
        // JDownloader can take five minutes to acknowledge the handoff.
        Some("remote.container.sendToJd") => Duration::from_secs(330),
        Some("desktop.file") if msg["payload"]["command"] == "remote.container.sendToJd" => {
            Duration::from_secs(330)
        }
        _ => limit,
    }
}

#[test]
fn handoff_deadline_covers_the_host_wait_on_both_transports() {
    let ordinary = Duration::from_secs(60);
    for kind in ["remote.container.sendToJd", "remote.container.preview"] {
        let local = request(kind, json!({}));
        let managed = request("desktop.file", json!({"command":kind}));
        for msg in [local, managed] {
            let wait = request_timeout(&msg, ordinary);
            if kind.ends_with("sendToJd") {
                assert!(wait > Duration::from_secs(300));
            } else {
                assert_eq!(wait, ordinary);
            }
        }
    }
}

async fn drive_with_deadline(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    rx: &mut mpsc::Receiver<Value>,
    notify: &impl Fn(Update),
    limit: Duration,
) -> io::Result<()> {
    drive_until(stream, rx, notify, limit, std::future::pending::<()>()).await
}

async fn drive_until(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    rx: &mut mpsc::Receiver<Value>,
    notify: &impl Fn(Update),
    limit: Duration,
    halt: impl std::future::Future,
) -> io::Result<()> {
    let (mut r, mut w) = tokio::io::split(stream);
    // Register before writing. Even a response to a very short command
    // cannot race its registration. A deadline retires both lanes: a timed
    // out write may still have committed and must never be retried here.
    // The Host dispatches requests serially per connection. A ping queued
    // behind a download must not expire before the download itself. Keep
    // the original send time for ordinary pipelined traffic, but give the
    // next request its own budget after any long operation completes.
    let deadlines = std::cell::RefCell::new(std::collections::VecDeque::new());
    let changed = tokio::sync::Notify::new();
    let writer = async {
        while let Some(msg) = rx.recv().await {
            let id = msg["id"].as_str().ok_or_else(invalid)?.to_owned();
            let wait = request_timeout(&msg, limit);
            deadlines
                .borrow_mut()
                .push_back((id, tokio::time::Instant::now() + wait, wait));
            changed.notify_one();
            timeout(Duration::from_secs(15), write(&mut w, &msg)).await??;
        }
        Ok(())
    };
    let expiry = async {
        loop {
            let next = deadlines.borrow().front().map(|entry| entry.1);
            if let Some(at) = next {
                tokio::select! {
                    _=changed.notified()=>{},
                    _=tokio::time::sleep_until(at)=>{
                        if deadlines.borrow().front().is_some_and(|entry| entry.1 <= tokio::time::Instant::now()){
                            return Err(io::ErrorKind::TimedOut.into());
                        }
                    }
                }
            } else {
                changed.notified().await;
            }
        }
    };
    let reader = async {
        let mut batch = Vec::new();
        let mut pending = std::collections::HashMap::<String, usize>::new();
        let timer = sleep(Duration::ZERO);
        tokio::pin!(timer);
        loop {
            let next = read(&mut r);
            tokio::pin!(next);
            let msg = loop {
                tokio::select! {
                    msg=&mut next=>break msg?,
                    _=&mut timer,if !batch.is_empty()=>{
                        notify(Update::Events(std::mem::take(&mut batch)));
                        pending.clear();
                    }
                }
            };
            if let Some(id) = msg["replyTo"].as_str() {
                let mut queue = deadlines.borrow_mut();
                if let Some(index) = queue.iter().position(|entry| entry.0 == id) {
                    let (_, _, wait) = queue.remove(index).unwrap();
                    if index == 0 && wait > limit {
                        let now = tokio::time::Instant::now();
                        for (_, at, budget) in queue.iter_mut() {
                            *at = now + *budget;
                        }
                    }
                    drop(queue);
                    changed.notify_one();
                    if !batch.is_empty() {
                        notify(Update::Events(std::mem::take(&mut batch)));
                        pending.clear();
                    }
                    notify(Update::Reply(msg));
                }
                continue;
            }
            if batch.is_empty() {
                timer
                    .as_mut()
                    .reset(tokio::time::Instant::now() + Duration::from_millis(100));
            }
            if msg["type"] == "job.event"
                && msg["payload"]["eventType"] == "progress"
                && let Some(id) = msg["payload"]["job"]["id"].as_str()
            {
                if let Some(index) = pending.insert(id.to_owned(), batch.len()) {
                    pending.insert(id.to_owned(), index);
                    batch[index] = msg;
                    continue;
                }
            } else {
                pending.clear();
            }
            batch.push(msg);
            if batch.len() >= 256 || batch.last().is_some_and(|e| e["type"] == "host.exiting") {
                notify(Update::Events(std::mem::take(&mut batch)));
                pending.clear();
            }
        }
    };
    tokio::pin!(reader);
    // When the other lane ends, cancel even a partially blocked write,
    // close the command queue and only drain the existing framed reader.
    let failure = tokio::select! {
            biased;
            _=halt=>Ok(()),
    outcome=async {tokio::select! {
                result=&mut reader=>Ok(result),
                result=writer=>Err(result),
                result=expiry=>Err(result),
            }}=>match outcome {Ok(done)=>return done,Err(failed)=>failed},
        };
    rx.close();
    let _ = timeout(Duration::from_millis(250), &mut reader).await;
    failure
}

#[tokio::test]
async fn lifecycle_edges_survive_progress_coalescing_before_reply() {
    let (stream, mut peer) = tokio::io::duplex(8192);
    let (tx, mut rx) = mpsc::channel(1);
    tx.send(request("job.add", json!({}))).await.unwrap();
    let (updates, mut received) = mpsc::unbounded_channel();
    let run = async {
        let _ = drive_with_deadline(
            stream,
            &mut rx,
            &|u| updates.send(u).unwrap(),
            Duration::from_secs(2),
        )
        .await;
    };
    let check = async {
        let id = read(&mut peer).await.unwrap()["id"].clone();
        for event in ["added", "progress", "progress", "completed", "updated"] {
            write(
                &mut peer,
                &request("job.event", json!({"eventType":event,"job":{"id":"j"}})),
            )
            .await
            .unwrap();
        }
        write(
            &mut peer,
            &json!({"v":1,"type":"job.addResult","replyTo":id}),
        )
        .await
        .unwrap();
        let mut events = vec![];
        while let Some(Update::Events(batch)) = received.recv().await {
            events.extend(batch.into_iter().map(|v| v["payload"]["eventType"].clone()));
        }
        assert_eq!(events, ["added", "progress", "completed", "updated"]);
    };
    timeout(Duration::from_secs(3), async {
        tokio::select! {_ = run => panic!("pipe stopped"), _ = check => ()}
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn slow_update_survives_the_ordinary_deadline_and_reaches_ready() {
    let mut dialog = crate::updates::Updates::default();
    dialog.open(&json!({"hostKind":"windows","hostVersion":"0.10.0","capabilities":["updater"]}));
    dialog.reply(
        "update.checkResult",
        &json!({"ok":true,"status":"updateAvailable",
        "availableVersion":"0.10.2","size":1024,"sha256":"ab".repeat(32)}),
    );
    let (stream, mut peer) = tokio::io::duplex(8192);
    let (tx, rx) = mpsc::channel(4);
    let (updates, mut received) = mpsc::unbounded_channel();
    let check = async {
        for action in ["update.download", "update.install"] {
            let (kind, payload) = dialog.action(action).expect("update action available");
            assert_eq!(kind, action);
            tx.send(request(&kind, payload)).await.unwrap();
            tx.send(request("host.ping", json!({}))).await.unwrap();
            let req = read(&mut peer).await.unwrap();
            let ping = read(&mut peer).await.unwrap();
            sleep(Duration::from_secs(61)).await;
            let result = format!("{kind}Result");
            write(
                &mut peer,
                &json!({"v":1,"type":result,"replyTo":req["id"],
                "payload":{"ok":true,"size":1024,"sha256":"ab".repeat(32)}}),
            )
            .await
            .unwrap();
            let Some(Update::Reply(reply)) = received.recv().await else {
                panic!("lost update")
            };
            assert_eq!(reply["type"], result);
            dialog.reply(&result, &reply["payload"]);
            sleep(Duration::from_secs(2)).await;
            write(
                &mut peer,
                &json!({"v":1,"type":"host.actionResult","replyTo":ping["id"]}),
            )
            .await
            .unwrap();
            assert!(matches!(received.recv().await, Some(Update::Reply(_))));
        }
    };
    let notify = |u| updates.send(u).unwrap();
    tokio::select! {
        result = drive(stream, rx, &notify) => panic!("pipe stopped: {result:?}"),
        _ = check => (),
    }
}

#[tokio::test]
async fn silent_connected_peer_expires_even_with_partial_header() {
    let (stream, mut peer) = tokio::io::duplex(4096);
    let (tx, mut rx) = mpsc::channel(1);
    tx.send(request("job.add", json!({}))).await.unwrap();
    peer.write_all(&[44, 0]).await.unwrap();
    let result = timeout(
        Duration::from_secs(2),
        drive_with_deadline(
            stream,
            &mut rx,
            &|_| panic!("no reply expected"),
            Duration::from_millis(40),
        ),
    )
    .await
    .unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(read(&mut peer).await.unwrap()["type"], "job.add");
}

// The paired server cannot speak for the local Host. While displaying a
// remote server keep a read-only local subscription without a job snapshot.
pub(crate) fn watch_local_exit(
    path: String,
    notify: Arc<dyn Fn(Update) + Send + Sync>,
) -> tokio::sync::oneshot::Sender<()> {
    let (stop, end) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            let listen = async {
                let mut backoff = 1;
                loop {
                    if let Ok(Ok(mut stream)) =
                        timeout(Duration::from_secs(10), open(&hello_path(&path))).await
                        && wait_for_exit(&mut stream).await.is_ok()
                    {
                        notify(Update::LocalHostExiting);
                        return;
                    }
                    sleep(Duration::from_secs(backoff)).await;
                    backoff = (backoff * 2).min(30);
                }
            };
            tokio::select! {_=end=>{},_=listen=>{}}
        });
    });
    stop
}

async fn wait_for_exit(stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> io::Result<()> {
    let hello = timeout(Duration::from_secs(10), async {
        write(
            stream,
            &request(
                "client.hello",
                json!({"snapshot":false,"events":true,"role":"desktop"}),
            ),
        )
        .await?;
        read(stream).await
    })
    .await??;
    match hello["type"].as_str() {
        Some("host.exiting") => return Ok(()),
        Some("server.hello") => {}
        _ => return Err(invalid()),
    }
    loop {
        if read(stream).await?["type"] == "host.exiting" {
            return Ok(());
        }
    }
}

#[tokio::test]
async fn lifecycle_subscription_requires_explicit_local_shutdown() {
    for sequence in [
        vec!["server.hello", "job.event"],
        vec!["host.exiting"],
        vec!["server.hello", "job.event", "host.exiting"],
    ] {
        let (mut client, mut peer) = tokio::io::duplex(4096);
        let expected = sequence.contains(&"host.exiting");
        let server = async move {
            let hello = read(&mut peer).await.unwrap();
            assert_eq!(
                hello["payload"],
                json!({"events":true,"snapshot":false,"role":"desktop"})
            );
            for kind in sequence {
                write(&mut peer, &request(kind, json!({}))).await.unwrap();
            }
        };
        let (result, ()) = tokio::join!(wait_for_exit(&mut client), server);
        assert_eq!(result.is_ok(), expected);
    }
}

#[tokio::test]
async fn exit_is_delivered_before_immediate_eof() {
    let (stream, mut peer) = tokio::io::duplex(4096);
    let (_tx, rx) = mpsc::channel(1);
    let (send, mut got) = mpsc::unbounded_channel();
    for kind in ["archive.changed", "host.exiting"] {
        write(&mut peer, &request(kind, json!({}))).await.unwrap();
    }
    drop(peer);
    let _ = drive(stream, rx, &|u| send.send(u).unwrap()).await;
    assert!(
        matches!(got.try_recv(),Ok(Update::Events(batch)) if batch.len()==2 && batch[1]["type"]=="host.exiting")
    );
}

#[tokio::test]
async fn retired_writer_cannot_send_while_draining_exit() {
    let (stream, mut peer) = tokio::io::duplex(4096);
    let (tx, mut rx) = mpsc::channel(1);
    tx.try_send(request("job.remove", json!({}))).unwrap();
    let (send, mut got) = mpsc::unbounded_channel();
    write(&mut peer, &request("host.exiting", json!({})))
        .await
        .unwrap();
    peer.shutdown().await.unwrap();
    let _ = drive_until(
        stream,
        &mut rx,
        &|u| send.send(u).unwrap(),
        Duration::from_secs(1),
        std::future::ready(()),
    )
    .await;
    assert!(tx.is_closed());
    assert!(matches!(got.try_recv(),Ok(Update::Events(batch)) if batch[0]["type"]=="host.exiting"));
    assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn exiting_instead_of_local_hello_closes_the_window() {
    let (mut client, mut peer) = tokio::io::duplex(4096);
    write(&mut peer, &request("host.exiting", json!({})))
        .await
        .unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    assert!(
        local_frame(&mut client, &|u| tx.send(u).unwrap())
            .await
            .is_err()
    );
    assert!(matches!(rx.try_recv(), Ok(Update::LocalHostExiting)));
}
