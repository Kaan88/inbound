//! Windows activation for the single main window.
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::null;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::oneshot;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenSessionId};
use windows_sys::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcess, INFINITE, OpenEventW,
    OpenMutexW, OpenProcessToken, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects,
    WaitForSingleObject,
};

fn user_key(pipe: &str) -> io::Result<&str> {
    pipe.strip_prefix(r"\\.\pipe\DownloadManager-")
        .filter(|key| key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid local pipe identity"))
}

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain([0]).collect()
}

fn event(name: Option<&str>) -> io::Result<(OwnedHandle, bool)> {
    let name = name.map(wide);
    // SAFETY: the optional terminated name lives through the call. Each successful
    // create/open returns a new handle, transferred exactly once to OwnedHandle.
    unsafe {
        let raw = CreateEventW(null(), 0, 0, name.as_ref().map_or(null(), |n| n.as_ptr()));
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let created = GetLastError() != ERROR_ALREADY_EXISTS;
        Ok((OwnedHandle::from_raw_handle(raw), created))
    }
}

// Existence, not signal state, reserves the Host. The handle moves to the
// worker and survives a disconnected UI. Process termination releases it.
pub(crate) fn reserve_local_removal(pipe: &str) -> io::Result<OwnedHandle> {
    let name = format!(r"Global\Inbound.Sites.Remove.{}", user_key(pipe)?);
    let (handle, created) = event(Some(&name))?;
    if !created {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(handle)
}

fn set(event: &OwnedHandle) -> io::Result<()> {
    // SAFETY: the borrowed event remains open throughout SetEvent.
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// A secondary holds only a client connection, never the ownership handle or
// WinUI events. An old connection cannot deliver to a replacement instance.
pub struct Events {
    client: Option<Mutex<File>>,
    owner: Option<Owner>,
}

type Listener = Box<dyn Fn(usize, Option<Box<dyn FnOnce() + Send>>) + Send>;
struct Owner {
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<io::Result<()>>>,
    start: Option<oneshot::Sender<Listener>>,
}

// Disconnect even when the runtime cancels a pending read during shutdown.
// A client left open by an old launch must not keep a server instance alive.
struct Connection(NamedPipeServer);

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.0.disconnect();
    }
}

fn ack_name(id: Uuid) -> String {
    format!(r"Local\Inbound.ActivationAck.{id}")
}

fn session_id() -> io::Result<u32> {
    let mut raw = std::ptr::null_mut();
    let mut session = 0u32;
    let mut len = 0;
    // SAFETY: the process pseudo-handle is borrowed. The returned token is
    // owned, and TokenSessionId writes one DWORD into the supplied buffer.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenSessionId,
            (&raw mut session).cast(),
            size_of::<u32>() as u32,
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(session)
}

fn deliver(packet: [u8; 17], notify: &Listener) {
    let code = packet[0] as usize;
    if code > 3 {
        return;
    }
    let Ok(id) = Uuid::from_slice(&packet[1..]) else {
        return;
    };
    let name = wide(&ack_name(id));
    // SAFETY: the terminated name is live and success transfers one handle.
    let ack = unsafe {
        let raw = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if raw.is_null() {
            // Sender timed out or exited before dispatch. Never replay it.
            return;
        }
        OwnedHandle::from_raw_handle(raw)
    };
    notify(
        code,
        Some(Box::new(move || {
            let _ = set(&ack);
        })),
    );
}

// WinUI only speaks the original four events. Keep accepting its launches,
// but never infer successful Rust delivery from an unacknowledged SetEvent.
struct Legacy {
    stop: Arc<OwnedHandle>,
    listener: Option<JoinHandle<()>>,
}

impl Legacy {
    fn start(base: &str, tx: tokio::sync::mpsc::UnboundedSender<usize>) -> io::Result<Self> {
        let stop = Arc::new(event(None)?.0);
        let wake = stop.clone();
        let settings = event(Some(&format!("{base}.Settings")))?.0;
        let open = event(Some(&format!("{base}.Open")))?.0;
        let updates = event(Some(&format!("{base}.Updates")))?.0;
        let (show, created) = event(Some(base))?;
        if !created {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Another Inbound window owns activation but cannot acknowledge requests. Close it and try again.",
            ));
        }
        let listener = thread::Builder::new()
            .name("WinUI activation".into())
            .spawn(move || {
                let handles =
                    [&*wake, &show, &settings, &open, &updates].map(AsRawHandle::as_raw_handle);
                loop {
                    // SAFETY: the thread owns all five handles until the wait ends.
                    let result = unsafe {
                        WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
                    };
                    match result {
                        WAIT_OBJECT_0 => break,
                        index @ 1..=4 => {
                            if tx.send(index as usize - 1).is_err() {
                                break;
                            }
                        }
                        _ => {
                            eprintln!("Activation wait failed: {}", io::Error::last_os_error());
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            stop,
            listener: Some(listener),
        })
    }
}

impl Drop for Legacy {
    fn drop(&mut self) {
        let _ = set(&self.stop);
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

impl Events {
    pub fn acquire() -> io::Result<Self> {
        let pipe = crate::ipc::local_pipe()?;
        Self::named(&format!(
            r"Local\DownloadManager.UI.Show.{}",
            user_key(&pipe)?
        ))
    }

    fn named(base: &str) -> io::Result<Self> {
        let path = format!(
            r"\\.\pipe\Inbound.Activation.{}.{}",
            session_id()?,
            base.trim_start_matches(r"Local\")
        );
        let base = base.to_owned();
        let (ready, result) = mpsc::sync_channel(1);
        let (stop, mut shutdown) = oneshot::channel::<()>();
        let (start, mut listen) = oneshot::channel::<Listener>();
        let worker = thread::Builder::new().name("Window activation".into()).spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            runtime.block_on(async move {
                // FILE_FLAG_FIRST_PIPE_INSTANCE elects a sole server. Closing
                // the server releases it even if clients retain their ends.
                let mut server = match ServerOptions::new().first_pipe_instance(true)
                    .reject_remote_clients(true).create(&path) {
                    Ok(server) => Connection(server),
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                        let file = OpenOptions::new().write(true)
                            .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
                            .open(&path)?;
                        let _ = ready.send(Some(file));
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                let (tx, mut legacy) = tokio::sync::mpsc::unbounded_channel();
                let _legacy = Legacy::start(&base, tx)?;
                if ready.send(None).is_err() { return Ok(()); }
                let mut notify = None;
                let (tx, mut packets) = tokio::sync::mpsc::channel(32);
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut shutdown => return Ok(()),
                        result = &mut listen, if notify.is_none() => match result {
                            Ok(f) => notify = Some(f), Err(_) => return Ok(()),
                        },
                        Some(packet) = packets.recv(), if notify.is_some() => {
                            if let Some(f) = &notify { deliver(packet, f); }
                        },
                        Some(code) = legacy.recv(), if notify.is_some() => {
                            if let Some(f) = &notify { f(code,None); }
                        },
                        connected = server.0.connect() => {
                            connected?;
                            let next = ServerOptions::new().reject_remote_clients(true).create(&path)?;
                            let mut client = std::mem::replace(&mut server, Connection(next));
                            let tx = tx.clone();
                            tokio::spawn(async move {
                                let mut packet = [0; 17];
                                while client.0.read_exact(&mut packet).await.is_ok() {
                                    if tx.send(packet).await.is_err() { break; }
                                }
                            });
                        }
                    }
                }
            })
        })?;
        let mut owner = Owner {
            stop: Some(stop),
            worker: Some(worker),
            start: Some(start),
        };
        match result.recv() {
            Ok(None) => Ok(Self {
                client: None,
                owner: Some(owner),
            }),
            Ok(Some(file)) => Ok(Self {
                client: Some(Mutex::new(file)),
                owner: None,
            }),
            Err(_) => {
                owner.join()?;
                Err(io::Error::other("Activation worker stopped during startup"))
            }
        }
    }

    pub fn owner(&self) -> bool {
        self.owner.is_some()
    }

    pub fn signal(&self, code: usize) -> io::Result<()> {
        self.signal_with_timeout(code, 5000)
    }

    fn signal_with_timeout(&self, code: usize, timeout: u32) -> io::Result<()> {
        if code > 3 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let client = self.client.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        let mut file = client
            .lock()
            .map_err(|_| io::Error::other("Activation channel failed"))?;
        let id = Uuid::new_v4();
        let (ack, created) = event(Some(&ack_name(id)))?;
        if !created {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let mut packet = [0; 17];
        packet[0] = code as u8;
        packet[1..].copy_from_slice(id.as_bytes());
        file.write_all(&packet)?;
        // SAFETY: this request owns the unique acknowledgment until wait returns.
        match unsafe { WaitForSingleObject(ack.as_raw_handle(), timeout) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The running Inbound window did not acknowledge the launch.",
            )),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// `notify` should post to the UI without waiting for it: drop joins this thread.
    pub fn listen(
        &mut self,
        notify: impl Fn(usize, Option<Box<dyn FnOnce() + Send>>) + Send + 'static,
    ) -> io::Result<()> {
        self.owner
            .as_mut()
            .and_then(|o| o.start.take())
            .ok_or(io::ErrorKind::AlreadyExists)?
            .send(Box::new(notify))
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

impl Owner {
    fn join(&mut self) -> io::Result<()> {
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != thread::current().id()
        {
            return worker
                .join()
                .map_err(|_| io::Error::other("Activation worker panicked"))?;
        }
        Ok(())
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Err(e) = self.join() {
            eprintln!("Window activation failed: {e}");
        }
    }
}

/// Best effort on connection attempts. IPC reports connection failures.
pub fn ensure_host() {
    static LAST_ATTEMPT: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(pipe) = crate::ipc::local_pipe() else {
        return;
    };
    let Ok(key) = user_key(&pipe) else { return };
    let name = wide(&format!(r"Local\DownloadManager.Host.{key}"));
    // SAFETY: name is terminated and live; a successful open gives us one
    // closeable handle. Never acquire or release ownership of the Host mutex.
    unsafe {
        let mutex = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
        if !mutex.is_null() {
            drop(OwnedHandle::from_raw_handle(mutex));
            return;
        }
        // Access denial and other errors are not evidence of absence.
        if GetLastError() != ERROR_FILE_NOT_FOUND {
            return;
        }
    }
    let Ok(mut last) = LAST_ATTEMPT.lock() else {
        return;
    };
    if last.is_some_and(|time| time.elapsed() < Duration::from_secs(5)) {
        return;
    }
    *last = Some(Instant::now());
    drop(last);
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe.with_file_name("DownloadManager.Host.exe"))
            .arg("--background")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_profile_hashes_become_kernel_names() {
        let pipe = r"\\.\pipe\DownloadManager-0123456789abcdef";
        assert_eq!(user_key(pipe).unwrap(), "0123456789abcdef");
        for bad in [
            "short",
            "0123456789abcde\\",
            "0123456789abcde\0",
            "0123456789abcdef.Open",
        ] {
            assert!(user_key(&format!(r"\\.\pipe\DownloadManager-{bad}")).is_err());
        }
        assert!(user_key(r"\\other\pipe\DownloadManager-0123456789abcdef").is_err());
    }

    #[test]
    fn isolated_owner_receives_pending_and_live_requests_then_releases_name() -> io::Result<()> {
        let base = format!(r"Local\Inbound.ActivationTest.{}", uuid::Uuid::new_v4());
        let mut owner = Events::named(&base)?;
        assert!(owner.owner());
        let mut sender = Events::named(&base)?;
        assert!(!sender.owner());
        assert!(sender.listen(|_, _| {}).is_err());
        assert!(sender.signal(4).is_err());
        assert_eq!(
            sender.signal_with_timeout(2, 0).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );

        let (tx, rx) = std::sync::mpsc::channel();
        owner.listen(move |code, ack| {
            tx.send(code).unwrap();
            if let Some(ack) = ack {
                ack();
            }
        })?;
        assert!(owner.listen(|_, _| {}).is_err());
        let receive = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        for code in 0..4 {
            sender.signal(code)?;
            assert_eq!(receive(), code);
        }
        drop(owner);
        assert!(matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
        let mut replacement = Events::named(&base)?;
        assert!(replacement.owner());
        let (tx, rx) = mpsc::channel();
        replacement.listen(move |code, ack| {
            tx.send(code).unwrap();
            if let Some(ack) = ack {
                ack();
            }
        })?;
        assert!(sender.signal_with_timeout(1, 100).is_err());
        Events::named(&base)?.signal(3)?;
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
        Ok(())
    }

    #[test]
    fn legacy_owner_blocks_duplicate_and_legacy_senders_still_work() -> io::Result<()> {
        let base = format!(r"Local\Inbound.ActivationTest.{}", Uuid::new_v4());
        let (legacy, _) = event(Some(&base))?;
        assert!(matches!(Events::named(&base), Err(e) if e.kind() == io::ErrorKind::AlreadyExists));
        drop(legacy);
        let mut owner = Events::named(&base)?;
        let (tx, rx) = mpsc::channel();
        owner.listen(move |code, ack| {
            tx.send(code).unwrap();
            if let Some(ack) = ack {
                ack();
            }
        })?;
        for (code, suffix) in ["", ".Settings", ".Open", ".Updates"].iter().enumerate() {
            let (handle, created) = event(Some(&format!("{base}{suffix}")))?;
            assert!(!created);
            set(&handle)?;
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), code);
        }
        Ok(())
    }

    #[test]
    fn callback_destroying_owner_neither_joins_itself_nor_acks() -> io::Result<()> {
        let base = format!(r"Local\Inbound.ActivationTest.{}", Uuid::new_v4());
        let mut owner = Events::named(&base)?;
        let sender = Events::named(&base)?;
        let (tx, rx) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        owner.listen(move |_, _| {
            drop(rx.recv().unwrap());
            done.send(()).unwrap();
        })?;
        tx.send(owner).unwrap();
        assert!(sender.signal_with_timeout(1, 500).is_err());
        finished.recv_timeout(Duration::from_secs(2)).unwrap();
        Ok(())
    }
}
