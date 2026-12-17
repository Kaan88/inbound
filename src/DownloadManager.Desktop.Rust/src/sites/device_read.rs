//! One reviewed remote file -> this UI device. Keep the instance on the
//! originating connection. Bind each returned token to the envelope id;
//! chunks themselves carry neither an offset nor a stream id. Never retry
//! a read. On disconnect drop the instance (the Host sweeps idle streams).
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const CHUNK: usize = 1024 * 1024;
const INVALID: &str = "The file changed or the Host sent an invalid download reply.";
const LOCAL: &str = "Could not save the file. Check the destination and available space.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Open,
    Read,
    Close,
    Finished,
}

pub(crate) struct DeviceRead {
    source: Value,
    destination: PathBuf,
    expected: u64,
    written: u64,
    part: Option<Part>,
    pins: Pins,
    stream: Option<String>,
    step: Step,
    pending: Option<Uuid>,
    error: Option<&'static str>,
}

impl DeviceRead {
    /// Call with a fresh folder picked on this PC, never a Host-supplied
    /// folder. Hold the pins through review. No file is created until the
    /// caller confirms by draining next_command. Drop on any review change.
    pub(crate) fn review(site: &str, path: &str, size: u64, folder: &Path) -> io::Result<Self> {
        let name = path.rsplit('/').next().unwrap_or_default();
        if !valid_id(site)
            || size > i64::MAX as u64
            || !path.starts_with('/')
            || path.encode_utf16().count() > 4096
            || path.chars().any(unsafe_char)
            || !path[1..]
                .split('/')
                .all(|s| !matches!(s, "" | "." | "..") && !s.contains('\\'))
            || !local_name(name)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let pins = pin_folder(folder)?;
        let destination = folder.join(name);
        absent(&pins, &destination)?;
        Ok(Self {
            source: json!({"id":site,"path":path}),
            destination,
            expected: size,
            written: 0,
            part: None,
            pins,
            stream: None,
            step: Step::Open,
            pending: None,
            error: None,
        })
    }

    pub(crate) fn destination(&self) -> &Path {
        &self.destination
    }

    pub(crate) fn progress(&self) -> (u64, u64) {
        (self.written, self.expected)
    }

    /// Check after each drain, including one that returned no command.
    pub(crate) fn outcome(&self) -> Option<Result<(), &'static str>> {
        (self.step == Step::Finished).then(|| self.error.map_or(Ok(()), Err))
    }

    pub(crate) fn next_command(&mut self) -> Option<(Uuid, String, Value)> {
        if self.pending.is_some() {
            return None;
        }
        let (kind, body) = match self.step {
            Step::Open => {
                match absent(&self.pins, &self.destination)
                    .and_then(|()| Part::create(&self.pins, &self.destination))
                {
                    Ok(part) => self.part = Some(part),
                    Err(_) => {
                        self.stop(LOCAL);
                        return None;
                    }
                }
                ("sites.device.readOpen", self.source.clone())
            }
            Step::Read => ("sites.device.read", json!({"streamId":self.stream})),
            Step::Close => ("sites.device.close", json!({"streamId":self.stream})),
            Step::Finished => return None,
        };
        let token = Uuid::new_v4();
        self.pending = Some(token);
        Some((token, kind.into(), body))
    }

    /// A pending open must still be delivered so its stream can be closed.
    /// An outstanding read can be retired immediately: close cancels it.
    pub(crate) fn cancel(&mut self) {
        if matches!(self.step, Step::Open | Step::Read) {
            self.stop("Download cancelled.");
        }
    }

    fn stop(&mut self, reason: &'static str) {
        self.part = None;
        self.error.get_or_insert(reason);
        if self.stream.is_some() {
            self.pending = None;
            self.step = Step::Close;
        } else if self.pending.is_none() {
            self.step = Step::Finished;
        }
    }

    /// For a correlated transport failure use an empty kind and null body.
    pub(crate) fn reply(&mut self, token: Uuid, kind: &str, body: &Value) -> bool {
        if self.pending != Some(token) {
            return false;
        }
        self.pending = None;
        match self.step {
            Step::Open => {
                if kind == "sites.device.stream" {
                    self.stream = body["streamId"]
                        .as_str()
                        .filter(|s| valid_id(s))
                        .map(str::to_owned);
                }
                if self.error.is_some()
                    || self.stream.is_none()
                    || body["ok"] != true
                    || body["name"].as_str()
                        != self.destination.file_name().and_then(|n| n.to_str())
                    || body["size"].as_u64() != Some(self.expected)
                {
                    self.stop(INVALID);
                } else {
                    self.step = Step::Read;
                }
            }
            Step::Read => {
                if let Err(reason) = self.chunk(kind, body) {
                    self.stop(reason);
                }
            }
            Step::Close => {
                if kind != "sites.result" || body["ok"] != true {
                    self.error =
                        Some("Download stopped. The Host did not confirm closing the stream.");
                }
                self.stream = None;
                self.step = Step::Finished;
            }
            Step::Finished => return false,
        }
        true
    }

    fn chunk(&mut self, kind: &str, body: &Value) -> Result<(), &'static str> {
        if kind != "sites.device.chunk" || body["ok"] != true {
            return Err(INVALID);
        }
        // DeviceReadAsync fills the entire buffer unless it reaches EOF.
        // An exact multiple of CHUNK ends with a separate empty done reply.
        let remaining = self.expected - self.written;
        let count = remaining.min(CHUNK as u64) as usize;
        let done = count < CHUNK;
        let data = body["data"].as_str().ok_or(INVALID)?;
        if body["done"] != done || data.len() != count.div_ceil(3) * 4 {
            return Err(INVALID);
        }
        let bytes = STANDARD.decode(data).map_err(|_| INVALID)?;
        if bytes.len() != count {
            return Err(INVALID);
        }
        let part = self.part.as_mut().ok_or(LOCAL)?;
        part.file.write_all(&bytes).map_err(|_| LOCAL)?;
        self.written += count as u64;
        if done {
            self.stream = None; // Host already closed it.
            part.file.sync_all().map_err(|_| LOCAL)?;
            part.publish(&self.destination).map_err(|_| LOCAL)?;
            self.part = None;
            self.step = Step::Finished;
        }
        Ok(())
    }
}

fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

fn local_name(s: &str) -> bool {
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use unix::{Part, Pins, absent, pin_folder};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
type Pins = Vec<File>;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn absent(_: &Pins, path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
struct Part {
    file: File,
    #[cfg(windows)]
    published: bool,
}

#[cfg(windows)]
use {
    std::os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    windows_sys::Win32::Storage::FileSystem::*,
};

#[cfg(windows)]
fn pin_folder(folder: &Path) -> io::Result<Vec<File>> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let raw = folder.to_str().ok_or_else(invalid)?;
    if !folder.is_absolute()
        || !raw.as_bytes()[0].is_ascii_alphabetic()
        || !raw.get(1..3).is_some_and(|s| matches!(s, ":\\" | ":/"))
    {
        return Err(invalid());
    }
    let mut path = PathBuf::from(&raw[..3]);
    let root: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: terminated drive root; exclude network and unknown drives.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
        return Err(invalid());
    }
    let mut pins = Vec::new();
    for name in raw[3..].trim_end_matches(['\\', '/']).split(['\\', '/']) {
        if !local_name(name) {
            return Err(invalid());
        }
        path.push(name);
        // Walk top-down without following even the final component. Hold
        // each directory without write/delete sharing through publication
        // so it cannot be renamed or converted to a junction mid-review.
        let pin = File::options()
            .access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        let meta = pin.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid());
        }
        pins.push(pin);
    }
    Ok(pins)
}

#[cfg(windows)]
impl Part {
    fn create(_: &Pins, destination: &Path) -> io::Result<Self> {
        let path = destination.with_file_name(format!(".{}.part", Uuid::new_v4()));
        let file = File::options()
            .write(true)
            .create_new(true)
            .access_mode(FILE_GENERIC_WRITE | DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(0)
            .open(path)?;
        Ok(Self {
            file,
            published: false,
        })
    }

    fn publish(&mut self, destination: &Path) -> io::Result<()> {
        // NT's simple rename uses the open file's parent. The Win32 wrapper
        // instead expands relative names against the process working directory.
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtSetInformationFile(
                file: *mut std::ffi::c_void,
                status: *mut [usize; 2],
                info: *mut std::ffi::c_void,
                len: u32,
                class: u32,
            ) -> i32;
        }
        let wide: Vec<_> = destination
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .encode_wide()
            .collect();
        if wide.len() > 32767 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let size = size_of::<FILE_RENAME_INFO>() + wide.len() * 2;
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: pointer-aligned, zeroed buffer with space for the UTF-16
        // tail. ReplaceIfExists stays false even if the name just appeared.
        unsafe {
            (*info).FileNameLength = (wide.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                wide.as_ptr(),
                (&raw mut (*info).FileName).cast(),
                wide.len(),
            );
            let mut status = [0usize; 2];
            const FILE_RENAME_INFORMATION: u32 = 10;
            if NtSetInformationFile(
                self.file.as_raw_handle(),
                &mut status,
                info.cast(),
                size as u32,
                FILE_RENAME_INFORMATION,
            ) < 0
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        self.published = true;
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for Part {
    fn drop(&mut self) {
        if !self.published {
            let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
            // SAFETY: only delete our still-exclusive unpublished handle.
            unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfo,
                    (&raw const disposition).cast(),
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                );
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn pin_folder(_: &Path) -> io::Result<Vec<File>> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl Part {
    fn create(_: &Pins, _: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn publish(&mut self, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::fs;

    const SITE: &str = "0123456789abcdef0123456789abcdef";
    const STREAM: &str = "abcdef0123456789abcdef0123456789";

    struct Folder(PathBuf);

    fn private_dir(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(path).unwrap();
        }
        #[cfg(windows)]
        fs::create_dir(path).unwrap();
    }

    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("inbound-read-{}", Uuid::new_v4()));
            private_dir(&dir);
            #[cfg(unix)]
            let dir = dir.canonicalize().unwrap();
            Self(dir)
        }

        fn review(&self, size: u64) -> DeviceRead {
            DeviceRead::review(SITE, "/a/file.bin", size, &self.0).unwrap()
        }

        fn empty(&self) -> bool {
            fs::read_dir(&self.0).unwrap().next().is_none()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn request(read: &mut DeviceRead, kind: &str) -> Uuid {
        let (token, command, body) = read.next_command().unwrap();
        assert_eq!(command, kind);
        if kind == "sites.device.readOpen" {
            assert_eq!(body, json!({"id":SITE,"path":"/a/file.bin"}));
        } else {
            assert_eq!(body, json!({"streamId":STREAM}));
        }
        assert!(read.next_command().is_none());
        token
    }

    fn opened(size: u64) -> Value {
        json!({"ok":true,"name":"file.bin","streamId":STREAM,"size":size})
    }

    fn open(read: &mut DeviceRead, size: u64) {
        let token = request(read, "sites.device.readOpen");
        assert!(read.reply(token, "sites.device.stream", &opened(size)));
    }

    fn closed(read: &mut DeviceRead) {
        let token = request(read, "sites.device.close");
        assert!(read.reply(token, "sites.result", &json!({"ok":true})));
        assert!(read.outcome().unwrap().is_err());
        assert!(read.next_command().is_none());
    }

    #[test]
    fn exact_boundary_waits_for_correlated_eof_before_publishing() {
        let folder = Folder::new();
        let mut read = folder.review(CHUNK as u64);
        assert!(folder.empty());
        open(&mut read, CHUNK as u64);
        let token = request(&mut read, "sites.device.read");
        let data = vec![99; CHUNK];
        let chunk = json!({"ok":true,"done":false,"data":STANDARD.encode(&data)});
        assert!(read.reply(token, "sites.device.chunk", &chunk));
        assert_eq!(read.progress(), (CHUNK as u64, CHUNK as u64));
        let eof = request(&mut read, "sites.device.read");
        assert!(!read.reply(token, "sites.device.chunk", &chunk));
        assert!(!read.destination().exists());
        assert!(read.reply(
            eof,
            "sites.device.chunk",
            &json!({"ok":true,"done":true,"data":""})
        ));
        assert_eq!(read.outcome(), Some(Ok(())));
        assert_eq!(fs::read(read.destination()).unwrap(), data);
        assert!(read.next_command().is_none());
    }

    #[test]
    fn cancellation_drains_late_open_and_retires_inflight_reads() {
        let folder = Folder::new();
        for opening in [true, false] {
            let mut read = folder.review(0);
            let token = request(&mut read, "sites.device.readOpen");
            if opening {
                read.cancel();
                assert!(read.next_command().is_none());
                assert!(read.reply(token, "sites.device.stream", &opened(0)));
            } else {
                read.reply(token, "sites.device.stream", &opened(0));
                let pending = request(&mut read, "sites.device.read");
                read.cancel();
                assert!(!read.reply(
                    pending,
                    "sites.device.chunk",
                    &json!({"ok":true,"done":true,"data":""})
                ));
            }
            assert!(folder.empty());
            closed(&mut read);
        }
    }

    #[test]
    fn rejects_changed_open_bad_base64_wrong_lengths_and_missing_eof() {
        let folder = Folder::new();
        let mut changed = folder.review(1);
        open(&mut changed, 2);
        closed(&mut changed);
        for (data, done) in [("!!!!", true), ("", true), ("YWI=", true), ("YQ==", false)] {
            let mut read = folder.review(1);
            open(&mut read, 1);
            let token = request(&mut read, "sites.device.read");
            read.reply(
                token,
                "sites.device.chunk",
                &json!({"ok":true,"done":done,"data":data}),
            );
            closed(&mut read);
            assert!(folder.empty());
        }
    }

    #[test]
    fn late_collision_preserves_other_file_and_drop_removes_only_our_part() {
        let folder = Folder::new();
        let mut read = folder.review(1);
        open(&mut read, 1);
        drop(read);
        assert!(folder.empty());
        let mut read = folder.review(1);
        open(&mut read, 1);
        let token = request(&mut read, "sites.device.read");
        fs::write(read.destination(), b"other").unwrap();
        read.reply(
            token,
            "sites.device.chunk",
            &json!({"ok":true,"done":true,"data":"YQ=="}),
        );
        assert!(read.outcome().unwrap().is_err());
        assert_eq!(fs::read(read.destination()).unwrap(), b"other");
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 1);
        assert!(DeviceRead::review(SITE, "/file.bin", 1, &folder.0).is_err());
    }

    #[cfg(unix)]
    fn finish_empty(read: &mut DeviceRead) {
        let token = request(read, "sites.device.read");
        assert!(read.reply(
            token,
            "sites.device.chunk",
            &json!({"ok":true,"done":true,"data":""})
        ));
        assert_eq!(read.outcome(), Some(Err(LOCAL)));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_ancestors_and_dangling_destination_even_at_commit() {
        use std::os::unix::fs::symlink;
        let folder = Folder::new();
        let nested = folder.0.join("nested");
        private_dir(&nested);
        let link = folder.0.join("alias");
        symlink(&folder.0, &link).unwrap();
        assert!(DeviceRead::review(SITE, "/file.bin", 0, &link.join("nested")).is_err());

        let mut read = folder.review(0);
        open(&mut read, 0);
        let missing = folder.0.join("missing");
        symlink(&missing, read.destination()).unwrap();
        assert!(DeviceRead::review(SITE, "/file.bin", 0, &folder.0).is_err());
        finish_empty(&mut read);
        assert_eq!(fs::read_link(read.destination()).unwrap(), missing);
        assert!(!missing.exists());
    }

    #[cfg(unix)]
    #[test]
    fn replaced_folder_blocks_open_and_commit_and_cleanup_uses_pin() {
        for started in [false, true] {
            let folder = Folder::new();
            let selected = folder.0.join("selected");
            let moved = folder.0.join("moved");
            private_dir(&selected);
            let mut read = DeviceRead::review(SITE, "/a/file.bin", 0, &selected).unwrap();
            if started {
                open(&mut read, 0);
            }
            fs::rename(&selected, &moved).unwrap();
            fs::create_dir(&selected).unwrap();
            if started {
                finish_empty(&mut read);
            } else {
                assert!(read.next_command().is_none());
                assert_eq!(read.outcome(), Some(Err(LOCAL)));
            }
            for dir in [&selected, &moved] {
                assert!(fs::read_dir(dir).unwrap().next().is_none());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn substituted_part_is_neither_published_nor_deleted() {
        let folder = Folder::new();
        let mut read = folder.review(0);
        open(&mut read, 0);
        let part = fs::read_dir(&folder.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_file(&part).unwrap();
        fs::write(&part, b"other").unwrap();
        finish_empty(&mut read);
        assert!(!read.destination().exists());
        assert_eq!(fs::read(part).unwrap(), b"other");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_shared_non_sticky_folder() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new();
        fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o770)).unwrap();
        assert!(DeviceRead::review(SITE, "/file.bin", 0, &folder.0).is_err());
        assert!(folder.empty());
    }

    #[cfg(windows)]
    #[test]
    fn never_follow_a_reparse_ancestor() {
        let folder = Folder::new();
        let real = folder.0.join("real");
        fs::create_dir_all(real.join("child")).unwrap();
        let link = folder.0.join("link");
        if let Err(e) = std::os::windows::fs::symlink_dir(&real, &link) {
            if e.raw_os_error() == Some(1314) {
                return; // Creating symlinks requires Developer Mode or privilege.
            }
            panic!("{e}");
        }
        assert!(DeviceRead::review(SITE, "/file.bin", 1, &link.join("child")).is_err());
    }

    #[test]
    fn invalid_names_and_ambiguous_paths_never_start() {
        let folder = Folder::new();
        for path in [
            "/../x",
            "//x",
            "/x:ads",
            "/x.",
            "/x ",
            "/a\\b",
            "/con .txt",
            "/LpT².zip",
            "/x\u{202e}txt",
        ] {
            assert!(DeviceRead::review(SITE, path, 1, &folder.0).is_err());
        }
        assert!(DeviceRead::review(SITE, "/x", 1, &folder.0.join("..")).is_err());
        assert!(folder.empty());
    }
}
