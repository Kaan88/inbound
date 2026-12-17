//! Launch data only. `root` is the current user's trusted data directory.
//! A wakeup is a hint: snapshot the queue, then claim each record before reading.
//! Torrent inputs are suggestions for review, never paths to open in this module.
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    Show,
    Settings,
    Updates,
    Progress,
    Job(String, Option<String>),
    ManualJob(String, Option<String>),
    ShowJob(String),
    Package(String, Option<String>),
    Torrents(Vec<String>, bool),
}

const SHOW_JOB: &str = "show-job.request";
const MARK: &str = "from-download\n";
const MAX_INPUT: usize = 64 * 1024;
const MAX_RECORD: usize = 3 * MAX_INPUT + MARK.len();
const MAX_BATCH: usize = 512;
const SECOND: u64 = 10_000_000;

fn guid(s: &str) -> Option<String> {
    let id = Uuid::parse_str(s).ok()?;
    (!id.is_nil()).then(|| id.to_string())
}

fn server(s: &str) -> Option<String> {
    (s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

// A file URI must have an empty authority. Decode once, before validating
// components, so encoded separators cannot smuggle in a UNC or device path.
fn file_uri(s: &str) -> Option<String> {
    let tail = s.get(7..)?.strip_prefix('/')?;
    if tail.contains(['?', '#']) {
        return None;
    }
    let mut bytes = tail.bytes();
    let mut path = Vec::with_capacity(tail.len());
    while let Some(b) = bytes.next() {
        path.push(if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    let path = String::from_utf8(path).ok()?;
    #[cfg(unix)]
    return Some(format!("/{path}"));
    #[cfg(not(unix))]
    Some(path.replace('/', "\\"))
}

#[cfg(not(unix))]
fn local_component(s: &str) -> bool {
    if s.is_empty()
        || s.ends_with([' ', '.'])
        || s.contains([':', '*', '?', '"', '<', '>', '|'])
        || s.chars().any(char::is_control)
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
        "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn torrent(raw: &str) -> Option<String> {
    if raw.len() > MAX_RECORD || raw.chars().any(char::is_control) {
        return None;
    }
    let s = raw.trim().trim_matches('"').trim();
    if s.get(..8)
        .is_some_and(|v| v.eq_ignore_ascii_case("magnet:?"))
    {
        return (s.len() > 8 && s.encode_utf16().count() <= MAX_INPUT).then(|| s.to_owned());
    }
    let decoded;
    let s = if s
        .get(..7)
        .is_some_and(|v| v.eq_ignore_ascii_case("file://"))
    {
        decoded = file_uri(s)?;
        &decoded
    } else {
        s
    };
    if s.encode_utf16().count() > MAX_INPUT {
        return None;
    }
    #[cfg(unix)]
    return (s.starts_with('/')
        && !s.starts_with("//")
        && !s.contains("://")
        && !s.chars().any(char::is_control)
        && !s.split('/').any(|c| matches!(c, "." | ".."))
        && s.to_ascii_lowercase().ends_with(".torrent"))
    .then(|| s.to_owned());
    #[cfg(not(unix))]
    {
        let [drive, b':', b'/' | b'\\', ..] = s.as_bytes() else {
            return None;
        };
        (drive.is_ascii_alphabetic()
            && s[3..].split(['/', '\\']).all(local_component)
            && s.to_ascii_lowercase().ends_with(".torrent"))
        .then(|| s.to_owned())
    }
}

pub fn parse(args: &[String]) -> Result<Intent, String> {
    let bad = "Invalid desktop launch arguments.";
    if args.is_empty() {
        return Ok(Intent::Show);
    }
    if args.len() == 2 && args[0].eq_ignore_ascii_case("--page") {
        return match args[1].to_ascii_lowercase().as_str() {
            "settings" => Ok(Intent::Settings),
            "updates" => Ok(Intent::Updates),
            "update-progress" => Ok(Intent::Progress),
            _ => Err(bad.into()),
        };
    }
    let mut target = None;
    let mut remote = None;
    let mut manual = false;
    let mut from_download = false;
    let mut inputs = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.to_ascii_lowercase().as_str() {
            "--job" | "--package" | "--show-job" if target.is_none() => {
                target = Some((
                    arg.to_ascii_lowercase(),
                    guid(it.next().ok_or(bad)?).ok_or(bad)?,
                ));
            }
            "--server" if remote.is_none() => {
                remote = Some(server(it.next().ok_or(bad)?).ok_or(bad)?)
            }
            "--manual" if !manual => manual = true,
            "--from-download" if !from_download => from_download = true,
            "--open-torrent" if inputs.len() < MAX_BATCH => {
                let value = torrent(it.next().ok_or(bad)?).ok_or(bad)?;
                if !inputs.contains(&value) {
                    inputs.push(value);
                }
            }
            _ => return Err(bad.into()),
        }
    }
    if !inputs.is_empty() && target.is_none() && remote.is_none() && !manual {
        return Ok(Intent::Torrents(inputs, from_download));
    }
    if !inputs.is_empty() || from_download {
        return Err(bad.into());
    }
    let (kind, id) = target.ok_or(bad)?;
    match kind.as_str() {
        "--job" if manual => Ok(Intent::ManualJob(id, remote)),
        "--job" => Ok(Intent::Job(id, remote)),
        "--show-job" if remote.is_none() && !manual => Ok(Intent::ShowJob(id)),
        "--package" if !manual => Ok(Intent::Package(id, remote)),
        _ => Err(bad.into()),
    }
}

fn ticks() -> u64 {
    621_355_968_000_000_000
        + (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            / 100) as u64
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid activation request.")
}

struct Queue {
    dir: PathBuf,
    // Deny rename/delete while resolving and using descendants on Windows.
    #[cfg(windows)]
    _pins: Vec<fs::File>,
}

impl Queue {
    fn open(root: &Path, create: bool) -> io::Result<Self> {
        if !root.is_absolute()
            || root.parent().is_none()
            || root.components().any(|c| c == Component::ParentDir)
        {
            return Err(invalid());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let meta = root.symlink_metadata()?;
            if !meta.is_dir() || meta.uid() != super::uid() || meta.mode() & 0o022 != 0 {
                return Err(invalid());
            }
            let dir = root.join("open-requests");
            // Older Uno installations created this specific queue under the
            // user's umask. Tighten it only if it was never shared for write.
            if let Ok(m) = dir.symlink_metadata()
                && m.is_dir()
                && m.uid() == super::uid()
                && m.mode() & 0o022 == 0
                && m.mode() & 0o077 != 0
            {
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
            }
            super::private_dir(&dir, create)?;
            Ok(Self { dir })
        }
        #[cfg(not(unix))]
        {
            let mut dir = PathBuf::new();
            #[cfg(windows)]
            let mut pins = Vec::new();
            for part in root.join("open-requests").components() {
                dir.push(part);
                match part {
                    #[cfg(windows)]
                    Component::Prefix(p) if matches!(p.kind(), std::path::Prefix::Disk(_)) => {
                        continue;
                    }
                    Component::RootDir => {
                        #[cfg(windows)]
                        {
                            use std::os::windows::ffi::OsStrExt;
                            use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
                            let drive: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
                            // SAFETY: `drive` is a live, terminated drive root.
                            // Removable, fixed or RAM disk only.
                            if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6) {
                                return Err(invalid());
                            }
                        }
                        continue;
                    }
                    Component::Normal(s) if local_component(s.to_str().ok_or_else(invalid)?) => {}
                    _ => return Err(invalid()),
                }
                if create
                    && fs::symlink_metadata(&dir)
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                    && let Err(e) = fs::create_dir(&dir)
                    && e.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(e);
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
                    use windows_sys::Win32::Storage::FileSystem::*;
                    let pin = OpenOptions::new()
                        .access_mode(0)
                        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                        .open(&dir)?;
                    let meta = pin.metadata()?;
                    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                    {
                        return Err(invalid());
                    }
                    pins.push(pin);
                }
                #[cfg(not(windows))]
                if !fs::symlink_metadata(&dir)?.is_dir() {
                    return Err(invalid());
                }
            }
            Ok(Self {
                dir,
                #[cfg(windows)]
                _pins: pins,
            })
        }
    }

    fn publish(&self, name: &str, body: &str) -> io::Result<()> {
        let tmp = self.dir.join(format!("{}.tmp", Uuid::new_v4().simple()));
        let mut opts = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.write(true).create_new(true).open(&tmp)?;
        let result = (|| {
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, self.dir.join(name))
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

pub fn enqueue(root: &Path, intent: &Intent) -> io::Result<()> {
    let now = ticks();
    let body = match intent {
        Intent::ShowJob(id) => {
            let id = guid(id).ok_or_else(invalid)?;
            return Queue::open(root, true)?.publish(SHOW_JOB, &format!("{now:020} {id}"));
        }
        Intent::Job(id, remote) | Intent::ManualJob(id, remote) | Intent::Package(id, remote) => {
            let kind = if matches!(intent, Intent::Package(..)) {
                "package"
            } else {
                "job"
            };
            let id = guid(id).ok_or_else(invalid)?;
            let mut body = format!("--{kind} {id}");
            if matches!(intent, Intent::ManualJob(..)) {
                body.push_str(" --manual");
            }
            if let Some(s) = remote {
                body.push_str(&format!(" --server {}", server(s).ok_or_else(invalid)?));
            }
            body
        }
        Intent::Torrents(values, downloaded) => {
            if values.is_empty() || values.len() > MAX_BATCH {
                return Err(invalid());
            }
            let values = values
                .iter()
                .map(|s| torrent(s).ok_or_else(invalid))
                .collect::<io::Result<Vec<_>>>()?;
            let queue = Queue::open(root, true)?;
            let mark = if *downloaded { MARK } else { "" };
            for (i, value) in values.iter().enumerate() {
                let name = format!("{:020}-{}.request", now + i as u64, Uuid::new_v4().simple());
                queue.publish(&name, &format!("{mark}{value}"))?;
            }
            return Ok(());
        }
        Intent::Show => String::new(),
        Intent::Settings => "--page settings".into(),
        Intent::Updates => "--page updates".into(),
        Intent::Progress => "--page update-progress".into(),
    };
    // A separate extension keeps WinUI's *.request torrent drain away from these.
    Queue::open(root, true)?.publish(
        &format!("{now:020}-{}.activation", Uuid::new_v4().simple()),
        &body,
    )
}

fn read_record(path: &Path, limit: usize) -> io::Result<String> {
    let mut opts = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(0);
    }
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid());
    }
    let file = opts.read(true).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::*;
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // SAFETY: the handle stays open and the output is read only on success.
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0
            || unsafe { info.assume_init() }.nNumberOfLinks != 1
        {
            return Err(invalid());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 || meta.uid() != super::uid() || meta.mode() & 0o022 != 0 {
            return Err(invalid());
        }
    }
    let mut body = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut body)?;
    if body.len() > limit {
        return Err(invalid());
    }
    Ok(body)
}

fn record(name: &str) -> Option<(u64, bool)> {
    let (stem, ext) = name.rsplit_once('.')?;
    let (stamp, nonce) = stem.split_once('-')?;
    if !matches!(ext, "request" | "activation")
        || stamp.len() != 20
        || !stamp.bytes().all(|c| c.is_ascii_digit())
        || server(nonce).is_none()
    {
        return None;
    }
    Some((stamp.parse().ok()?, ext == "request"))
}

fn decode(name: &str, path: &Path, now: u64) -> Option<Intent> {
    if name == SHOW_JOB {
        let body = read_record(path, 128).ok()?;
        let (stamp, id) = body.split_once(' ')?;
        return (now.abs_diff(stamp.parse().ok()?) <= 60 * SECOND)
            .then_some(Intent::ShowJob(guid(id)?));
    }
    let (stamp, is_torrent) = record(name)?;
    if now.abs_diff(stamp) > (if is_torrent { 120 } else { 60 }) * SECOND {
        return None;
    }
    if is_torrent {
        let body = read_record(path, MAX_RECORD).ok()?;
        let value = torrent(body.strip_prefix(MARK).unwrap_or(&body))?;
        return Some(Intent::Torrents(vec![value], body.starts_with(MARK)));
    }
    let body = read_record(path, 128).ok()?;
    let args: Vec<_> = body.split_ascii_whitespace().map(String::from).collect();
    parse(&args)
        .ok()
        .filter(|i| !matches!(i, Intent::Torrents(..)))
}

pub fn drain(root: &Path) -> Vec<Intent> {
    let Ok(queue) = Queue::open(root, false) else {
        return vec![];
    };
    let Ok(entries) = fs::read_dir(&queue.dir) else {
        return vec![];
    };
    let mut names: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n == SHOW_JOB || record(n).is_some())
        .take(MAX_BATCH)
        .collect();
    names.sort_unstable();
    let now = ticks();
    let mut intents = Vec::new();
    let mut seen = HashSet::new();
    for name in names {
        let claim = queue.dir.join(format!("{}.claim", Uuid::new_v4().simple()));
        if fs::rename(queue.dir.join(&name), &claim).is_err() {
            continue;
        }
        let intent = decode(&name, &claim, now);
        let _ = fs::remove_file(claim);
        match intent {
            Some(Intent::Torrents(mut values, downloaded)) => {
                values.retain(|s| seen.insert((s.clone(), downloaded)));
                if values.is_empty() {
                    continue;
                }
                if let Some(Intent::Torrents(batch, mark)) = intents.last_mut()
                    && *mark == downloaded
                {
                    batch.extend(values);
                } else {
                    intents.push(Intent::Torrents(values, downloaded));
                }
            }
            Some(i) => intents.push(i),
            None => {}
        }
    }
    intents
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    const FILE: &str = "/tmp/a.torrent";
    #[cfg(not(unix))]
    const FILE: &str = r"C:\a.torrent";
    const ID: &str = "cc706fb2-8c87-43d3-94bc-959bdf34d671";
    const SERVER: &str = "badcafe0000000000000000000000001";
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("inbound-{}", Uuid::new_v4()));
            #[cfg(unix)]
            super::super::private_dir(&path, true).unwrap();
            #[cfg(not(unix))]
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn launch(args: &[&str]) -> Result<Intent, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn launch_targets_are_unambiguous() {
        assert_eq!(launch(&[]), Ok(Intent::Show));
        assert_eq!(launch(&["--page", "UPDATEs"]), Ok(Intent::Updates));
        assert_eq!(
            launch(&["--job", ID, "--manual", "--server", &SERVER.to_uppercase()]),
            Ok(Intent::ManualJob(ID.into(), Some(SERVER.into())))
        );
        assert!(launch(&["--show-job", ID, "--server", SERVER]).is_err());
        assert!(launch(&["--package", ID, "--server", "../bad"]).is_err());
        assert!(launch(&["--job", ID, "--package", ID]).is_err());
        assert!(launch(&["--page"]).is_err());
    }

    #[test]
    fn local_torrent_inputs_only() {
        for bad in [
            r"\\share\file.torrent",
            r"\\?\C:\file.torrent",
            "file://host/x.torrent",
            "file:///C:/%2e%2e/file.torrent",
            "C:/a:stream.torrent",
            "C:/nul.torrent",
            "https://host/a.torrent",
            "magnet:?x\n--server",
            "../file.torrent",
        ] {
            assert!(launch(&["--open-torrent", bad]).is_err());
        }
        #[cfg(unix)]
        {
            for bad in [
                "file:////host/a.torrent",
                "file:///tmp/%0a.torrent",
                "/tmp/../a.torrent",
                "file:///tmp/%00.torrent",
            ] {
                assert!(launch(&["--open-torrent", bad]).is_err());
            }
            assert_eq!(
                launch(&[
                    "--from-download",
                    "--open-torrent",
                    "file:///tmp/one%20two.torrent",
                    "--open-torrent",
                    "/tmp/one two.torrent"
                ]),
                Ok(Intent::Torrents(vec!["/tmp/one two.torrent".into()], true))
            );
        }
        #[cfg(not(unix))]
        assert_eq!(
            launch(&[
                "--from-download",
                "--open-torrent",
                "file:///C:/one%20two.torrent",
                "--open-torrent",
                r"C:\one two.torrent"
            ]),
            Ok(Intent::Torrents(vec![r"C:\one two.torrent".into()], true))
        );
    }

    #[test]
    fn winui_and_private_records_are_consumed_once() {
        let root = Temp::new();
        let q = Queue::open(&root.0, true).unwrap();
        q.publish(SHOW_JOB, &format!("{:020} {ID}", ticks()))
            .unwrap();
        q.publish(
            &format!("{:020}-{SERVER}.request", ticks()),
            &format!("from-download\n{FILE}"),
        )
        .unwrap();
        let items = drain(&root.0);
        assert!(items.contains(&Intent::ShowJob(ID.into())));
        assert!(items.contains(&Intent::Torrents(vec![FILE.into()], true)));
        for intent in [
            Intent::Package(ID.into(), None),
            Intent::ManualJob(ID.into(), Some(SERVER.into())),
            Intent::Job(ID.into(), Some(SERVER.into())),
            Intent::Package(ID.into(), Some(SERVER.into())),
            Intent::Progress,
        ] {
            enqueue(&root.0, &intent).unwrap();
            assert_eq!(drain(&root.0), vec![intent]);
        }
        assert!(drain(&root.0).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn private_queue_rejects_links_and_shared_writes() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = Temp::new();
        let other = Temp::new();
        let dir = root.0.join("open-requests");
        symlink(&other.0, &dir).unwrap();
        assert!(enqueue(&root.0, &Intent::Progress).is_err());
        fs::remove_file(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(enqueue(&root.0, &Intent::Progress).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        enqueue(&root.0, &Intent::Progress).unwrap();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(drain(&root.0), vec![Intent::Progress]);
    }

    #[test]
    fn bad_roots_and_invalid_batches_publish_nothing() {
        let root = Temp::new();
        assert!(enqueue(&root.0.join("nested/../outside"), &Intent::Progress).is_err());
        assert!(!root.0.join("nested").exists());
        let mixed = Intent::Torrents(
            vec!["magnet:?xt=ok".into(), r"\\host\share\a.torrent".into()],
            false,
        );
        assert!(enqueue(&root.0, &mixed).is_err());
        assert!(!root.0.join("open-requests").exists());
    }

    #[test]
    fn only_show_in_app_coalesces_across_launches() {
        let root = Temp::new();
        let last = launch(&["--show-job", ID]).unwrap();
        let automatic = launch(&["--job", ID]).unwrap();
        let manual = launch(&["--job", ID, "--manual"]).unwrap();
        assert_eq!(last, Intent::ShowJob(ID.into()));
        assert_eq!(automatic, Intent::Job(ID.into(), None));
        assert_eq!(manual, Intent::ManualJob(ID.into(), None));
        let batch = Intent::Torrents(vec!["magnet:?xt=a".into(), FILE.into()], true);
        enqueue(&root.0, &Intent::ShowJob(Uuid::new_v4().to_string())).unwrap();
        enqueue(&root.0, &automatic).unwrap();
        enqueue(&root.0, &manual).unwrap();
        enqueue(&root.0, &batch).unwrap();
        enqueue(&root.0, &last).unwrap();
        let items = drain(&root.0);
        assert_eq!(items.len(), 4);
        for expected in [automatic, manual, batch, last] {
            assert!(items.contains(&expected));
        }
        assert!(drain(&root.0).is_empty());
    }

    #[test]
    fn expired_future_oversized_and_linked_records_are_discarded() {
        let root = Temp::new();
        let q = Queue::open(&root.0, true).unwrap();
        let now = ticks();
        for stamp in [now - 130 * SECOND, now + 130 * SECOND] {
            q.publish(&format!("{stamp:020}-{SERVER}.request"), "magnet:?xt=a")
                .unwrap();
        }
        q.publish(SHOW_JOB, &format!("{:020} {ID}", now - 70 * SECOND))
            .unwrap();
        q.publish(
            &format!("{now:020}-{SERVER}.request"),
            &"x".repeat(MAX_RECORD + 1),
        )
        .unwrap();
        let original = root.0.join("original");
        fs::write(&original, "magnet:?xt=test").unwrap();
        fs::hard_link(
            &original,
            q.dir.join(format!("{:020}-{SERVER}.request", now + 1)),
        )
        .unwrap();
        q.publish("other.request", "unrelated").unwrap();
        assert!(drain(&root.0).is_empty());
        assert!(original.exists() && q.dir.join("other.request").exists());
    }
}
