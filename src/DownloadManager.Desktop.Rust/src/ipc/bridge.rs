use super::*;
use std::process::Stdio;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

fn spawn() -> io::Result<(Child, ChildStdout, ChildStdin)> {
    #[cfg(windows)]
    let path = std::env::current_exe()?.with_file_name("DownloadManager.Host.exe");
    #[cfg(unix)]
    let path = super::unix::host_path()?;
    let mut command = Command::new(path);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .arg("--desktop-server-bridge")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let reader = child.stdout.take().ok_or_else(invalid)?;
    let writer = child.stdin.take().ok_or_else(invalid)?;
    Ok((child, reader, writer))
}

pub(crate) fn manage(kind: String, body: Value, done: impl FnOnce(String, Value) + Send + 'static) {
    std::thread::spawn(move || {
        let run = async {
            let (mut child, mut reader, mut writer) = spawn()?;
            let msg = request(&kind, body);
            write(&mut writer, &msg).await?;
            drop(writer);
            let mut result = read(&mut reader).await?;
            if result["type"] != "server.result"
                || result["replyTo"] != msg["id"]
                || !child.wait().await?.success()
            {
                return Err(invalid());
            }
            Ok(result["payload"].take())
        };
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()
            .and_then(|rt| {
                rt.block_on(async { timeout(Duration::from_secs(65), run).await.ok()?.ok() })
            });
        done(kind, result.unwrap_or(Value::Null));
    });
}

async fn lane(target: &Value, events: bool) -> io::Result<(Child, ChildStdout, ChildStdin, Value)> {
    let (mut child, mut reader, mut writer) = spawn()?;
    let mut body = target.clone();
    body["events"] = json!(events);
    write(&mut writer, &request("server.connect", body)).await?;
    let hello = match read(&mut reader).await {
        Ok(hello) => hello,
        Err(e) => {
            drop(writer);
            if child.wait().await?.code() == Some(2) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    PairingEnded,
                ));
            }
            return Err(e);
        }
    };
    if hello["type"] != "server.hello" || !hello["payload"].is_object() {
        return Err(invalid());
    }
    Ok((child, reader, writer, hello))
}

pub(super) async fn session(
    target: &Value,
    queues: &Queues,
    notify: &impl Fn(Update),
) -> io::Result<()> {
    let ((_a, mut reader, writer, mut hello), (_b, slow_in, slow_out, _)) =
        timeout(Duration::from_secs(15), async {
            tokio::try_join!(lane(target, true), lane(target, false))
        })
        .await??;
    let mut snapshot = timeout(Duration::from_secs(15), read(&mut reader)).await??;
    if snapshot["type"] != "jobs.snapshot" || !snapshot["payload"]["jobs"].is_array() {
        return Err(invalid());
    }
    let (tx, rx) = mpsc::channel(64);
    let (slow_tx, slow_rx) = mpsc::channel(32);
    *queues.lock().unwrap() = Some([tx, slow_tx]);
    notify(Update::Ready {
        hello: hello["payload"].take(),
        snapshot: snapshot["payload"].take(),
    });
    tokio::select! {
        result=drive(tokio::io::join(reader,writer),rx,notify)=>result,
        result=drive(tokio::io::join(slow_in,slow_out),slow_rx,notify)=>result,
    }
}
