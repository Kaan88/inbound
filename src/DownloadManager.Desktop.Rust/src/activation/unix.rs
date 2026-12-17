//! ActivationSignal.cs: one main window and a one-byte notification. Jobs,
//! packages and progress all use the main window's queue in the Rust client.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, sync::oneshot, time::timeout};

const WAIT: Duration = Duration::from_secs(5);
const SIGNALS: &[u8] = b"sotu";

fn window_path(host: &Path) -> io::Result<PathBuf> {
    let key = host
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("DownloadManager-"))
        .and_then(|s| s.strip_suffix(".sock"))
        .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let hash = Sha256::digest(format!(r"Local\DownloadManager.UI.Show.{key}.Uno"));
    let short = u64::from_be_bytes(hash[..8].try_into().unwrap());
    Ok(host.with_file_name(format!("window-{short:016x}.sock")))
}

fn verify(stream: &tokio::net::UnixStream) -> io::Result<()> {
    if stream.peer_cred()?.uid() != super::uid() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub struct Events {
    client: Option<UnixStream>,
    listener: Option<UnixListener>,
    socket: Option<(PathBuf, u64)>,
    worker: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Events {
    pub fn acquire() -> io::Result<Self> {
        Self::named(window_path(Path::new(&crate::ipc::local_pipe()?))?)
    }

    fn named(path: PathBuf) -> io::Result<Self> {
        super::private_dir(path.parent().ok_or(io::ErrorKind::InvalidInput)?, true)?;
        // Serialize probe, stale socket removal and bind. Keep the lock file
        // across launches so contenders always lock the same inode.
        let election = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path.with_extension("lock"))?;
        election.lock()?;
        let mut events = Self {
            client: None,
            listener: None,
            socket: None,
            worker: None,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let result = runtime.block_on(async {
            let stream = timeout(WAIT, tokio::net::UnixStream::connect(&path)).await??;
            verify(&stream)?;
            stream.into_std()
        });
        match result {
            Ok(stream) => {
                stream.set_nonblocking(false)?;
                stream.set_write_timeout(Some(WAIT))?;
                stream.set_read_timeout(Some(WAIT))?;
                events.client = Some(stream);
                return Ok(events);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                let meta = path.symlink_metadata()?;
                if !meta.file_type().is_socket() || meta.uid() != super::uid() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                fs::remove_file(&path)?;
            }
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(&path)?;
        events.socket = Some((path.clone(), path.symlink_metadata()?.ino()));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        events.listener = Some(listener);
        Ok(events)
    }

    pub fn owner(&self) -> bool {
        self.socket.is_some()
    }

    pub fn signal(&self, code: usize) -> io::Result<()> {
        let mut client = self.client.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        let message = *SIGNALS.get(code).ok_or(io::ErrorKind::InvalidInput)?;
        client.write_all(&[message])?;
        let mut ack = [0];
        client.read_exact(&mut ack)?;
        if ack[0] != message {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub fn listen(
        &mut self,
        notify: impl Fn(usize, Option<Box<dyn FnOnce() + Send>>) + Send + 'static,
    ) -> io::Result<()> {
        let listener = self.listener.take().ok_or(io::ErrorKind::AlreadyExists)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let server = {
            let _guard = runtime.enter();
            tokio::net::UnixListener::from_std(listener)?
        };
        let (stop, mut shutdown) = oneshot::channel();
        let worker = thread::Builder::new()
            .name("Window activation".into())
            .spawn(move || {
                runtime.block_on(async move {
                    loop {
                        let request = async {
                            let (mut stream, _) = server.accept().await?;
                            verify(&stream)?;
                            let byte = timeout(Duration::from_secs(2), stream.read_u8()).await??;
                            let code = SIGNALS
                                .iter()
                                .position(|b| *b == byte)
                                .ok_or(io::ErrorKind::InvalidData)?;
                            Ok::<_, io::Error>((code, byte, stream.into_std()?))
                        };
                        let result = tokio::select! {
                            biased;
                            _ = &mut shutdown => break,
                            result = request => result,
                        };
                        if let Ok((code, byte, mut client)) = result {
                            // The UI acknowledges only after accepting the request.
                            notify(
                                code,
                                Some(Box::new(move || {
                                    let _ = client.write_all(&[byte]);
                                })),
                            );
                        }
                    }
                });
            })?;
        self.worker = Some((stop, worker));
        Ok(())
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        if let Some((stop, worker)) = self.worker.take() {
            let _ = stop.send(());
            let _ = worker.join();
        }
        if let Some((path, ino)) = self.socket.take()
            && path.symlink_metadata().is_ok_and(|m| m.ino() == ino)
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// Match HostConnection.EnsureStartedOnLinux and DetachedProcess.Start.
/// Connection attempts report startup failures to the UI.
pub fn ensure_host() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else { return };
    if last.is_some_and(|t| t.elapsed() < WAIT) {
        return;
    }
    *last = Some(Instant::now());
    drop(last);
    let _ = thread::Builder::new()
        .name("Start Inbound Host".into())
        .spawn(|| {
            let Ok(path) = crate::ipc::local_pipe() else {
                return;
            };
            if UnixStream::connect(path).is_ok() {
                return;
            }
            let Ok(program) = crate::ipc::unix::host_path() else {
                return;
            };
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg(if cfg!(target_os = "macos") {
                r#""$0" "$@" &"#
            } else {
                r#"exec setsid -f "$0" "$@""#
            });
            let _ = command
                .arg(program)
                .arg("--background")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uno_name_and_signals() {
        assert_eq!(
            window_path(Path::new("/tmp/DownloadManager-0123456789abcdef.sock")).unwrap(),
            Path::new("/tmp/window-94602cfafb674cb3.sock")
        );
        assert_eq!(SIGNALS, b"sotu");
    }

    #[test]
    fn stale_socket_reclaimed_and_only_ui_acknowledges() {
        let dir = PathBuf::from("/tmp").join(format!("inbound-{}", uuid::Uuid::new_v4()));
        super::super::private_dir(&dir, true).unwrap();
        let path = dir.join("window.sock");
        drop(UnixListener::bind(&path).unwrap());
        let mut owner = Events::named(path.clone()).unwrap();
        assert!(owner.owner());
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        let (tx, rx) = std::sync::mpsc::channel();
        owner
            .listen(move |code, ack| {
                tx.send(code).unwrap();
                if code != 3 {
                    ack.unwrap()();
                }
            })
            .unwrap();
        for code in 0..4 {
            let second = Events::named(path.clone()).unwrap();
            assert!(!second.owner());
            assert_eq!(second.signal(code).is_ok(), code != 3);
            assert_eq!(rx.recv_timeout(WAIT).unwrap(), code);
        }
        drop(owner);
        assert!(!path.exists());
        assert!(Events::named(path).unwrap().owner());
        fs::remove_dir_all(dir).unwrap();
    }
}
