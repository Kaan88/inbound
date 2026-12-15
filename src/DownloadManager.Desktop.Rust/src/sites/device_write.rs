//! Snapshot a PC-picked file before review. The caller checks the managed
//! connection, capability and reviewed destination again before start, and
//! correlates each token on that same connection. Never replay a write.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};
use uuid::Uuid;

const LIMIT: u64 = 8 * 1024 * 1024;
const CHUNK: usize = 512 * 1024;
const CANCELLED: &str = "Upload cancelled.";
const INVALID: &str = "Upload stopped. Refresh the destination and confirm it again.";
const UNKNOWN: &str = "Upload outcome unknown. Refresh the destination before trying again.";
const EXISTS: &str = "A file already exists at the destination. It was not replaced.";

enum Step {
    Review,
    Open(Value),
    Write,
    Close(&'static str),
    Finished(Result<(), &'static str>),
}

pub(crate) struct DeviceWrite {
    name: String,
    bytes: Vec<u8>,
    offset: usize,
    stream: String,
    step: Step,
    pending: Option<Uuid>,
    cancelled: bool,
}

impl DeviceWrite {
    pub(crate) fn prepare(path: &Path, max: u64) -> io::Result<Self> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid)?;
        if !path.is_absolute() || !safe_name(name) || max == 0 {
            return Err(invalid());
        }
        let file = open_source(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > max.min(LIMIT) {
            return Err(invalid());
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(meta.len() + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != meta.len() {
            return Err(invalid());
        }
        Ok(Self {
            name: name.into(),
            bytes,
            offset: 0,
            stream: String::new(),
            step: Step::Review,
            pending: None,
            cancelled: false,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    pub(crate) fn start(&mut self, site: &Value, folder: &str, listing: &str) -> bool {
        if !matches!(self.step, Step::Review)
            || site["kind"] != "s3"
            || !site["id"].as_str().is_some_and(valid_id)
            || !valid_id(listing)
            || !folder.starts_with('/')
            || folder.encode_utf16().count() > 4096
            || folder[1..].split('/').any(|s| {
                matches!(s, "" | "." | "..") || s.contains('\\') || s.chars().any(unsafe_char)
            })
        {
            return false;
        }
        self.step = Step::Open(json!({
            "id":site["id"], "folder":folder, "listing":listing,
            "name":self.name, "size":self.size(), "replace":false
        }));
        true
    }

    fn end(&self) -> usize {
        (self.offset + CHUNK).min(self.bytes.len())
    }

    pub(crate) fn command(&mut self) -> Option<(Uuid, String, Value)> {
        if self.pending.is_some() {
            return None;
        }
        let (kind, body) = match &self.step {
            Step::Open(body) => ("sites.device.createOpen", body.clone()),
            Step::Write => {
                let end = self.end();
                let data = STANDARD.encode(&self.bytes[self.offset..end]);
                (
                    "sites.device.write",
                    json!({
                        "streamId":self.stream, "data":data, "last":end == self.bytes.len()
                    }),
                )
            }
            Step::Close(_) => ("sites.device.close", json!({"streamId":self.stream})),
            _ => return None,
        };
        let token = Uuid::new_v4();
        self.pending = Some(token);
        Some((token, kind.into(), body))
    }

    /// Drain the pending reply even after cancellation. Only the last write
    /// publishes; once dispatched it can still succeed and cannot be recalled.
    pub(crate) fn cancel(&mut self) {
        if self.pending.is_some() {
            self.cancelled = true;
            return;
        }
        match self.step {
            Step::Review | Step::Open(_) => self.step = Step::Finished(Err(CANCELLED)),
            Step::Write => self.step = Step::Close(CANCELLED),
            _ => {}
        }
    }

    /// Use an empty kind and null body for a lost reply. If disconnected,
    /// retire any resulting close the same way; never send it on a new Host.
    pub(crate) fn reply(&mut self, token: Uuid, kind: &str, body: &Value) -> bool {
        if self.pending != Some(token) {
            return false;
        }
        self.pending = None;
        let ok = body["ok"] == true && body["problem"].is_null() && body["message"].is_null();
        self.step = match self.step {
            Step::Open(_) => {
                let stream = body["streamId"].as_str().filter(|id| valid_id(id));
                let reason = if self.cancelled { CANCELLED } else { INVALID };
                if let Some(id) = stream.filter(|_| kind == "sites.device.stream") {
                    self.stream = id.into();
                    if !self.cancelled
                        && ok
                        && body["name"] == self.name
                        && body["size"].as_u64() == Some(self.size())
                    {
                        Step::Write
                    } else {
                        Step::Close(reason)
                    }
                } else {
                    Step::Finished(Err(reason))
                }
            }
            Step::Write => {
                let end = self.end();
                let last = end == self.bytes.len();
                let chunk = kind == "sites.device.chunk" && body["data"].is_null();
                if last && kind != "sites.device.chunk" {
                    // No final acknowledgement: the request may never have
                    // reached the Host, or publication may already be complete.
                    Step::Close(UNKNOWN)
                } else if last {
                    // The Host closes the stream on the final write. A generic
                    // failure may mean that S3 accepted a PUT but lost its reply.
                    Step::Finished(if chunk && ok && body["done"] == true {
                        Ok(())
                    } else if chunk
                        && body["ok"] == false
                        && body["done"] == false
                        && body["message"] == EXISTS
                    {
                        Err(EXISTS)
                    } else {
                        Err(UNKNOWN)
                    })
                } else if self.cancelled {
                    Step::Close(CANCELLED)
                } else if chunk && ok && body["done"] == false {
                    self.offset = end;
                    Step::Write
                } else {
                    Step::Close(INVALID)
                }
            }
            Step::Close(reason) => Step::Finished(Err(
                if reason == UNKNOWN || (kind == "sites.result" && ok) {
                    reason
                } else {
                    "Upload stopped. The Host did not confirm closing the stream."
                },
            )),
            _ => return false,
        };
        true
    }

    pub(crate) fn outcome(&self) -> Option<Result<(), &'static str>> {
        match self.step {
            Step::Finished(result) => Some(result),
            _ => None,
        }
    }
}

fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

fn safe_name(s: &str) -> bool {
    if s.is_empty()
        || s.trim() != s
        || s.ends_with('.')
        || s.encode_utf16().count() > 255
        || s.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        || s.chars().any(unsafe_char)
    {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    })
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidInput.into()
}

#[cfg(windows)]
fn open_source(path: &Path) -> io::Result<File> {
    use std::os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::*;

    let raw = path.to_str().ok_or_else(invalid)?;
    if !raw.as_bytes()[0].is_ascii_alphabetic() || !matches!(raw.get(1..3), Some(":\\" | ":/")) {
        return Err(invalid());
    }
    let root = [raw.as_bytes()[0] as u16, 58, 92, 0];
    // SAFETY: NUL-terminated drive root. Exclude network and unknown drives.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
        return Err(invalid());
    }
    let mut current = std::path::PathBuf::from(&raw[..3]);
    let mut pins = Vec::new();
    let mut parts = raw[3..].split(['\\', '/']).peekable();
    while let Some(part) = parts.next() {
        if !safe_name(part) {
            return Err(invalid());
        }
        current.push(part);
        let mut options = File::options();
        options
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        if parts.peek().is_some() {
            // Pin every ancestor without delete sharing until the leaf is open.
            let pin = options
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(&current)?;
            let meta = pin.metadata()?;
            if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(invalid());
            }
            pins.push(pin);
        } else {
            let file = options.open(&current)?;
            // SAFETY: the structure contains only integer fields and FILETIMEs.
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: live file handle and writable output structure.
            if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1
            {
                return Err(invalid());
            }
            return Ok(file);
        }
    }
    Err(invalid())
}

#[cfg(unix)]
fn open_source(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    if path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(invalid());
    }
    for parent in path.ancestors().skip(1) {
        if !parent.symlink_metadata()?.is_dir() {
            return Err(invalid());
        }
    }
    let before = path.symlink_metadata()?;
    if !before.is_file() || before.nlink() != 1 {
        return Err(invalid());
    }
    let file = File::open(path)?;
    let after = file.metadata()?;
    if after.nlink() != 1 || before.dev() != after.dev() || before.ino() != after.ino() {
        return Err(invalid());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const SITE: &str = "11111111111111111111111111111111";
    const LISTING: &str = "22222222222222222222222222222222";
    const STREAM: &str = "33333333333333333333333333333333";

    fn prepared(size: usize) -> DeviceWrite {
        let path = std::env::temp_dir().join(format!("{}.bin", Uuid::new_v4()));
        fs::write(&path, vec![7; size]).unwrap();
        let upload = DeviceWrite::prepare(&path, LIMIT).unwrap();
        fs::remove_file(path).unwrap(); // writes must use the reviewed snapshot
        upload
    }

    fn open(w: &mut DeviceWrite) -> (Uuid, Value) {
        let site = json!({"id":SITE,"kind":"s3"});
        assert!(w.command().is_none());
        assert!(!w.start(&site, "/bucket", ""));
        assert!(!w.start(&site, "/", LISTING));
        assert!(!w.start(&site, "/bucket/../other", LISTING));
        assert!(!w.start(&json!({"id":SITE,"kind":"webdav"}), "/bucket", LISTING));
        assert!(w.start(&site, "/bucket", LISTING));
        let (token, kind, body) = w.command().unwrap();
        assert_eq!(kind, "sites.device.createOpen");
        assert_eq!(
            body,
            json!({"id":SITE,"folder":"/bucket","listing":LISTING,
            "name":w.name(),"size":w.size(),"replace":false})
        );
        assert!(w.command().is_none());
        (
            token,
            json!({"ok":true,"streamId":STREAM,"name":w.name(),"size":w.size()}),
        )
    }

    fn opened(size: usize) -> DeviceWrite {
        let mut w = prepared(size);
        let (token, reply) = open(&mut w);
        assert!(w.reply(token, "sites.device.stream", &reply));
        w
    }

    #[test]
    fn bounded_source_rejects_directories_and_links() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("source");
        fs::write(&path, b"123").unwrap();
        assert!(DeviceWrite::prepare(&dir, LIMIT).is_err());
        assert!(DeviceWrite::prepare(&path, 2).is_err());
        assert!(DeviceWrite::prepare(&path, 3).is_ok());
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        assert!(DeviceWrite::prepare(&path, u64::MAX).is_err());
        fs::write(&path, b"123").unwrap();
        let link = dir.join("link");
        fs::hard_link(&path, &link).unwrap();
        assert!(DeviceWrite::prepare(&link, LIMIT).is_err());
        fs::remove_file(&link).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(DeviceWrite::prepare(&link, LIMIT).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn chunks_are_single_flight_and_only_last_publishes() {
        for size in [0, CHUNK, CHUNK + 1] {
            let mut w = opened(size);
            let mut left = size;
            loop {
                let (token, kind, body) = w.command().unwrap();
                assert_eq!(kind, "sites.device.write");
                assert_eq!(body["streamId"], STREAM);
                assert_eq!(
                    STANDARD.decode(body["data"].as_str().unwrap()).unwrap(),
                    vec![7; left.min(CHUNK)]
                );
                left = left.saturating_sub(CHUNK);
                assert_eq!(body["last"], left == 0);
                let reply = json!({"ok":true,"done":left == 0});
                assert!(!w.reply(Uuid::nil(), "sites.device.chunk", &reply));
                assert!(w.command().is_none());
                assert!(w.reply(token, "sites.device.chunk", &reply));
                assert!(!w.reply(token, "sites.device.chunk", &reply));
                if left == 0 {
                    break;
                }
            }
            assert_eq!(w.outcome(), Some(Ok(())));
            assert!(w.command().is_none());
        }
    }

    #[test]
    fn cancel_or_bad_echo_closes_without_sending_bytes() {
        for cancel in [true, false] {
            let mut w = prepared(1);
            let (token, mut reply) = open(&mut w);
            if cancel {
                w.cancel();
            } else {
                reply["size"] = json!(2);
            }
            w.reply(token, "sites.device.stream", &reply);
            let (close, kind, body) = w.command().unwrap();
            assert_eq!(kind, "sites.device.close");
            assert_eq!(body, json!({"streamId":STREAM}));
            w.reply(close, "sites.result", &json!({"ok":true}));
            assert_eq!(
                w.outcome(),
                Some(Err(if cancel { CANCELLED } else { INVALID }))
            );
        }
    }

    #[test]
    fn failed_nonfinal_write_retires_token_and_closes_once() {
        let mut w = opened(CHUNK + 1);
        let (token, _, body) = w.command().unwrap();
        assert_eq!(body["last"], false);
        assert!(w.reply(token, "error", &Value::Null));
        let (close, kind, body) = w.command().unwrap();
        assert_eq!(kind, "sites.device.close");
        assert_eq!(body, json!({"streamId":STREAM}));
        assert!(!w.reply(
            token,
            "sites.device.chunk",
            &json!({"ok":true,"done":false})
        ));
        assert!(w.command().is_none());
        assert!(w.reply(close, "sites.result", &json!({"ok":true})));
        assert_eq!(w.outcome(), Some(Err(INVALID)));
        assert!(w.command().is_none());
    }

    #[test]
    fn early_done_stops_and_lost_final_is_never_retried() {
        let mut w = opened(CHUNK + 1);
        let token = w.command().unwrap().0;
        w.reply(token, "sites.device.chunk", &json!({"ok":true,"done":true}));
        assert_eq!(w.command().unwrap().1, "sites.device.close");
        for (body, outcome) in [
            (Value::Null, Err(UNKNOWN)),
            (json!({"ok":true,"done":false}), Err(UNKNOWN)),
            (
                json!({"ok":false,"done":false,"message":EXISTS}),
                Err(EXISTS),
            ),
            (json!({"ok":true,"done":true}), Ok(())),
        ] {
            let mut w = opened(1);
            let token = w.command().unwrap().0;
            w.cancel();
            w.reply(token, "sites.device.chunk", &body);
            assert_eq!(w.outcome(), Some(outcome));
            assert!(w.command().is_none());
        }
    }
}
