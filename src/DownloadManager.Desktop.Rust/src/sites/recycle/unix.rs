//! Same-volume home Trash only. Unix cannot atomically rename *by identity*.
//! Stage an exclusive rename in a private directory, then verify the entire
//! staged tree before publishing it. Rollback never overwrites; if rollback is
//! blocked, retain the staged payload and its original location for recovery.
#[path = "unix_fd.rs"]
mod fd;

use std::{
    collections::BTreeSet,
    ffi::{CStr, CString},
    fs::{File, Metadata},
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

const MAX_ITEMS: usize = 100_000;
const MAX_DEPTH: usize = 128;
const RECOVERY_PREFIX: &str = ".inbound-recovery-";

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Key(u64, u64, u64);

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Stamp {
    key: Key,
    mode: u32,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    fn new(file: &File, meta: &Metadata) -> io::Result<Self> {
        Ok(Self {
            key: Key(fd::mount(file, meta)?, meta.dev(), meta.ino()),
            mode: meta.mode(),
            len: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }

    pub(super) fn listing_id(&self) -> [u64; 9] {
        let Key(mount, dev, ino) = self.key;
        [
            mount,
            dev,
            ino,
            self.mode.into(),
            self.len,
            self.modified.0 as u64,
            self.modified.1 as u64,
            self.changed.0 as u64,
            self.changed.1 as u64,
        ]
    }

    pub(super) fn directory(&self) -> bool {
        u64::from(self.mode) & u64::from(libc::S_IFMT) == u64::from(libc::S_IFDIR)
    }
}

fn leaf(name: &[u8]) -> io::Result<CString> {
    let text = std::str::from_utf8(name).map_err(|_| fd::refused())?;
    if matches!(text, "" | "." | "..")
        || name
            .get(..RECOVERY_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(RECOVERY_PREFIX.as_bytes()))
        || text.contains(['/', '\\'])
        || text.chars().any(char::is_control)
    {
        return Err(fd::refused());
    }
    CString::new(name).map_err(|_| fd::refused())
}

struct Pinned {
    file: File,
    chain: Vec<Key>,
}

impl Pinned {
    fn open(path: &Path, create: bool) -> io::Result<Self> {
        let raw = path.as_os_str().as_bytes();
        let rest = raw.strip_prefix(b"/").ok_or_else(fd::refused)?;
        let mut file = fd::root()?;
        let mut chain = vec![Self::inspect(&file)?];
        if !rest.is_empty() {
            for name in rest.split(|&byte| byte == b'/') {
                let name = leaf(name)?;
                file = match fd::directory(&file, &name) {
                    Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                        make_dir(&file, &name)?;
                        let child = fd::directory(&file, &name)?;
                        Self::inspect(&child)?;
                        fd::sync_move(&file, &child)?;
                        child
                    }
                    result => result?,
                };
                chain.push(Self::inspect(&file)?);
            }
        }
        Ok(Self { file, chain })
    }

    fn inspect(file: &File) -> io::Result<Key> {
        let meta = file.metadata()?;
        fd::trusted(file, &meta, true)?;
        Ok(Stamp::new(file, &meta)?.key)
    }

    fn key(&self) -> Key {
        *self.chain.last().expect("pinned root")
    }

    fn recheck(&self, path: &Path) -> io::Result<()> {
        if Self::open(path, false)?.chain != self.chain {
            return Err(fd::refused());
        }
        Ok(())
    }
}

fn make_dir(parent: &File, name: &CStr) -> io::Result<()> {
    match fd::make_dir(parent, name) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

fn device(stat: &libc::stat) -> u64 {
    #[cfg(target_os = "linux")]
    {
        stat.st_dev
    }
    #[cfg(target_os = "macos")]
    {
        stat.st_dev as u64
    }
}

fn still_names(parent: &File, name: &CStr, original: &File) -> bool {
    let Ok(stat) = fd::stat(parent, name) else {
        return false;
    };
    original
        .metadata()
        .is_ok_and(|meta| (device(&stat), stat.st_ino) == (meta.dev(), meta.ino()))
}

fn inspect(parent: &File, name: &CStr, mount: u64) -> io::Result<(File, Metadata, Stamp)> {
    let pre = fd::stat(parent, name)?;
    let flags = match pre.st_mode & libc::S_IFMT {
        libc::S_IFDIR => libc::O_DIRECTORY | libc::O_RDONLY,
        libc::S_IFREG => {
            #[cfg(target_os = "linux")]
            let flags = libc::O_PATH;
            #[cfg(target_os = "macos")]
            let flags = libc::O_RDONLY;
            flags
        }
        _ => return Err(fd::refused()),
    };
    let file = fd::open(parent, name, flags)?;
    let meta = file.metadata()?;
    if u64::from(meta.mode()) != u64::from(pre.st_mode)
        || meta.dev() != device(&pre)
        || meta.ino() != pre.st_ino
        || meta.uid() != fd::uid()
        || (!meta.is_dir() && meta.nlink() != 1)
    {
        return Err(fd::refused());
    }
    fd::trusted(&file, &meta, false)?;
    let stamp = Stamp::new(&file, &meta)?;
    if stamp.key.0 != mount {
        return Err(fd::refused());
    }
    Ok((file, meta, stamp))
}

pub(super) fn inspect_listing(path: &Path) -> io::Result<(Metadata, Stamp)> {
    let parent = Pinned::open(path.parent().ok_or_else(fd::refused)?, false)?;
    let name = leaf(path.file_name().ok_or_else(fd::refused)?.as_bytes())?;
    inspect(&parent.file, &name, parent.key().0).map(|(_, meta, stamp)| (meta, stamp))
}

#[derive(PartialEq)]
struct Node {
    stamp: Stamp,
    descendants: Vec<(CString, Self)>,
}

impl Node {
    fn read(file: &File, stamp: Stamp, count: &mut usize, depth: usize) -> io::Result<Self> {
        if depth > MAX_DEPTH || *count >= MAX_ITEMS {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        *count += 1;
        let mut descendants = Vec::new();
        if stamp.directory() {
            for name in fd::names(file, MAX_ITEMS - *count)? {
                leaf(name.to_bytes())?;
                let (child, _, child_stamp) = inspect(file, &name, stamp.key.0)?;
                descendants.push((name, Self::read(&child, child_stamp, count, depth + 1)?));
            }
        }
        if Stamp::new(file, &file.metadata()?)? != stamp {
            return Err(fd::refused());
        }
        Ok(Self { stamp, descendants })
    }

    fn after_rename(&self, parent: &File, name: &CStr, original: &File) -> io::Result<Self> {
        let (file, _, stamp) = inspect(parent, name, self.stamp.key.0)?;
        let actual = Self::read(&file, stamp, &mut 0, 0)?;
        // Renaming can update the root ctime. All descendant stamps remain exact.
        let held = Stamp::new(original, &original.metadata()?)?;
        if held != actual.stamp
            || self.stamp.key != actual.stamp.key
            || self.stamp.mode != actual.stamp.mode
            || self.stamp.modified != actual.stamp.modified
            || self.stamp.len != actual.stamp.len
            || self.descendants != actual.descendants
        {
            return Err(fd::refused());
        }
        Ok(actual)
    }
}

struct Item {
    name: CString,
    expected: Node,
    // Hold each selected inode across the confirmation to prevent reuse.
    original: File,
}

pub(super) struct Reviewed {
    parent: PathBuf,
    pin: Pinned,
    items: Vec<Item>,
    count: usize,
}

impl Reviewed {
    pub(super) fn prepare(
        parent: &Path,
        rows: impl IntoIterator<Item = (String, [u64; 9], bool)>,
    ) -> io::Result<Self> {
        let pin = Pinned::open(parent, false)?;
        let mut items = Vec::new();
        let mut ids = BTreeSet::new();
        let mut count = 0;
        for (name, listing_id, directory) in rows {
            let name = leaf(name.as_bytes())?;
            let (original, _, stamp) = inspect(&pin.file, &name, pin.key().0)?;
            if !ids.insert(stamp.key)
                || stamp.listing_id() != listing_id
                || stamp.directory() != directory
            {
                return Err(fd::refused());
            }
            let expected = Node::read(&original, stamp, &mut count, 0)?;
            items.push(Item {
                name,
                expected,
                original,
            });
        }
        if items.is_empty() {
            return Err(fd::refused());
        }
        Ok(Self {
            parent: parent.to_owned(),
            pin,
            items,
            count,
        })
    }

    pub(super) fn item_count(&self) -> usize {
        self.count
    }

    fn check_item(&self, item: &Item, count: &mut usize) -> io::Result<()> {
        let (file, _, stamp) = inspect(&self.pin.file, &item.name, self.pin.key().0)?;
        if Node::read(&file, stamp, count, 0)? != item.expected {
            return Err(fd::refused());
        }
        Ok(())
    }

    pub(super) fn recycle(&self, location: &Path) -> Result<Vec<Receipt>, MoveError> {
        self.recycle_with(location, |_| Ok(()))
    }

    pub(super) fn recycle_with(
        &self,
        location: &Path,
        hook: impl Fn(MovePoint) -> io::Result<()>,
    ) -> Result<Vec<Receipt>, MoveError> {
        let total = self.items.len();
        let trash = self.preflight(location).map_err(|cause| MoveError {
            cause,
            completed: 0,
            total,
            recovery: None,
        })?;
        let mut receipts = Vec::new();
        for item in &self.items {
            let mut recovery = None;
            let result = self.recycle_one(&trash, item, &hook, &mut recovery);
            match result {
                Ok(receipt) => receipts.push(receipt),
                Err(cause) => {
                    return Err(MoveError {
                        cause,
                        completed: receipts.len(),
                        total,
                        recovery,
                    });
                }
            }
        }
        Ok(receipts)
    }

    fn preflight(&self, location: &Path) -> io::Result<Trash> {
        self.pin.recheck(&self.parent)?;
        let mut count = 0;
        for item in &self.items {
            self.check_item(item, &mut count)?;
        }
        // Inspect existing prefixes before creating Trash. Never create it
        // inside a selected directory, or stage inside the native Trash.
        let mut prefix = location;
        let base = loop {
            match Pinned::open(prefix, false) {
                Ok(pin) => break pin,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    prefix = prefix.parent().ok_or_else(fd::refused)?;
                }
                Err(e) => return Err(e),
            }
        };
        if self
            .items
            .iter()
            .any(|item| base.chain.contains(&item.expected.stamp.key))
            || base.key().0 != self.pin.key().0
        {
            return Err(fd::refused());
        }
        let trash = Trash::open(location, true)?;
        if trash.root.key().0 != self.pin.key().0
            || self.pin.chain.contains(&trash.root.key())
            || self
                .items
                .iter()
                .any(|item| trash.root.chain.contains(&item.expected.stamp.key))
        {
            return Err(fd::refused());
        }
        Ok(trash)
    }

    fn recycle_one(
        &self,
        trash: &Trash,
        item: &Item,
        hook: impl Fn(MovePoint) -> io::Result<()>,
        recovery: &mut Option<PathBuf>,
    ) -> io::Result<Receipt> {
        let held = item.original.try_clone()?;
        let parent = self.pin.file.try_clone()?;
        let target_name = trash.target_name(&item.name)?;
        let original = join(&self.parent, &item.name);
        let destination = trash.payload_path(&target_name);
        let mut stage = Stage::new(
            &self.pin,
            &self.parent,
            &original,
            &destination,
            item.expected.stamp.key,
        )?;
        self.pin.recheck(&self.parent)?;
        trash.root.recheck(&trash.location)?;
        trash.verify_layout()?;
        self.check_item(item, &mut 0)?;
        stage.verify()?;
        hook(MovePoint::BeforeStage)?;
        fd::rename(&self.pin.file, &item.name, &stage.dir, c"item")?;
        stage.retain = true;
        let mut staged = true;
        let result = (|| {
            fd::sync_move(&self.pin.file, &stage.dir)?;
            hook(MovePoint::AfterStage)?;
            stage.verify()?;
            let current = item
                .expected
                .after_rename(&stage.dir, c"item", &item.original)?;
            self.pin.recheck(&self.parent)?;
            trash.root.recheck(&trash.location)?;
            trash.verify_layout()?;
            let mut target = trash.reserve(target_name, &self.parent, &item.name)?;
            hook(MovePoint::BeforePublish)?;
            fd::rename(&stage.dir, c"item", &trash.files, &target.name)?;
            staged = false;
            target.published = true;
            let verify = || {
                trash.root.recheck(&trash.location)?;
                trash.verify_layout()?;
                #[cfg(target_os = "linux")]
                target.info.check()?;
                current.after_rename(&trash.files, &target.name, &item.original)
            };
            let expected = match verify() {
                Ok(expected) => expected,
                Err(error) => {
                    if still_names(&trash.files, &target.name, &item.original)
                        && fd::rename(&trash.files, &target.name, &stage.dir, c"item").is_ok()
                        && fd::sync_move(&trash.files, &stage.dir).is_ok()
                    {
                        staged = true;
                        target.published = false;
                    }
                    return Err(error);
                }
            };
            fd::sync_move(&stage.dir, &trash.files)?;
            stage.retain = false;
            Ok(Receipt {
                location: trash.location.clone(),
                trash_chain: trash.root.chain.clone(),
                files_key: trash.files_key,
                source: self.parent.clone(),
                source_chain: self.pin.chain.clone(),
                original: item.name.clone(),
                target: target.name.clone(),
                #[cfg(target_os = "linux")]
                info: target.info.key,
                expected,
                held,
                _parent: parent,
            })
        })();
        if result.is_err()
            && staged
            && self.pin.recheck(&self.parent).is_ok()
            && fd::rename(&stage.dir, c"item", &self.pin.file, &item.name).is_ok()
            && fd::sync_move(&stage.dir, &self.pin.file).is_ok()
        {
            stage.retain = false;
        }
        if stage.retain {
            *recovery = Some(stage.path());
        }
        result
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum MovePoint {
    BeforeStage,
    AfterStage,
    BeforePublish,
}

#[derive(Debug)]
pub(super) struct MoveError {
    cause: io::Error,
    completed: usize,
    total: usize,
    recovery: Option<PathBuf>,
}

impl std::fmt::Display for MoveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Move to Trash stopped. Confirmed {} of {} selected items moved. {}.",
            self.completed, self.total, self.cause
        )?;
        if let Some(path) = &self.recovery {
            write!(
                f,
                " Recovery folder: {}. The origin record lists the original and Trash paths.",
                path.display()
            )?;
        }
        Ok(())
    }
}

fn join(parent: &Path, name: &CStr) -> PathBuf {
    parent.join(std::ffi::OsStr::from_bytes(name.to_bytes()))
}

struct Trash {
    location: PathBuf,
    root: Pinned,
    files: File,
    files_key: Key,
    #[cfg(target_os = "linux")]
    info: File,
    #[cfg(target_os = "linux")]
    info_key: Key,
}

fn private_directory(file: &File) -> io::Result<Key> {
    let meta = file.metadata()?;
    if meta.uid() != fd::uid() || meta.mode() & 0o077 != 0 {
        return Err(fd::refused());
    }
    Pinned::inspect(file)
}

impl Trash {
    fn open(location: &Path, create: bool) -> io::Result<Self> {
        let root = Pinned::open(location, create)?;
        private_directory(&root.file)?;
        #[cfg(target_os = "linux")]
        let (files, info) = {
            if create {
                make_dir(&root.file, c"files")?;
                make_dir(&root.file, c"info")?;
            }
            let files = fd::directory(&root.file, c"files")?;
            let info = fd::directory(&root.file, c"info")?;
            if create {
                private_directory(&files)?;
                private_directory(&info)?;
                files.sync_all()?;
                info.sync_all()?;
                root.file.sync_all()?;
            }
            (files, info)
        };
        #[cfg(target_os = "macos")]
        let files = root.file.try_clone()?;
        let files_key = private_directory(&files)?;
        #[cfg(target_os = "linux")]
        let info_key = private_directory(&info)?;
        if files_key.0 != root.key().0 {
            return Err(fd::refused());
        }
        #[cfg(target_os = "linux")]
        if info_key.0 != root.key().0 || info_key == files_key {
            return Err(fd::refused());
        }
        Ok(Self {
            location: location.to_owned(),
            root,
            files,
            files_key,
            #[cfg(target_os = "linux")]
            info,
            #[cfg(target_os = "linux")]
            info_key,
        })
    }

    fn verify_layout(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if private_directory(&fd::directory(&self.root.file, c"files")?)? != self.files_key
            || private_directory(&fd::directory(&self.root.file, c"info")?)? != self.info_key
        {
            return Err(fd::refused());
        }
        private_directory(&self.root.file)?;
        Ok(())
    }

    fn payload_path(&self, name: &CStr) -> PathBuf {
        #[cfg(target_os = "linux")]
        return join(&self.location.join("files"), name);
        #[cfg(target_os = "macos")]
        return join(&self.location, name);
    }

    fn target_name(&self, original: &CStr) -> io::Result<CString> {
        // A pre-existing payload or its orphaned .trashinfo is a collision.
        // The later creation and publication still use exclusive operations.
        for name in [
            original.to_owned(),
            CString::new(format!("inbound-{}", uuid::Uuid::new_v4())).expect("UUID"),
        ] {
            if name.to_bytes().len() > 240 || !absent(&self.files, &name)? {
                continue;
            }
            #[cfg(target_os = "linux")]
            if !absent(&self.info, &Info::name(&name))? {
                continue;
            }
            return Ok(name);
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn reserve(&self, name: CString, parent: &Path, original: &CStr) -> io::Result<Reservation> {
        if !absent(&self.files, &name)? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        #[cfg(target_os = "linux")]
        let info = Info::create(&self.info, &name, parent, original)?;
        #[cfg(target_os = "macos")]
        let _ = (parent, original);
        Ok(Reservation {
            name,
            published: false,
            #[cfg(target_os = "linux")]
            info,
        })
    }
}

fn absent(parent: &File, name: &CStr) -> io::Result<bool> {
    match fd::stat(parent, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
        Ok(_) => Ok(false),
    }
}

struct Reservation {
    name: CString,
    published: bool,
    #[cfg(target_os = "linux")]
    info: Info,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if !self.published {
            let _ = self.info.remove();
        }
    }
}

#[cfg(target_os = "linux")]
struct Info {
    dir: File,
    name: CString,
    key: (u64, u64),
}

#[cfg(target_os = "linux")]
impl Info {
    fn name(payload: &CStr) -> CString {
        let mut name = payload.to_bytes().to_vec();
        name.extend_from_slice(b".trashinfo");
        CString::new(name).expect("checked filename")
    }

    fn create(dir: &File, payload: &CStr, parent: &Path, original: &CStr) -> io::Result<Self> {
        let folder = dir.try_clone()?;
        let name = Self::name(payload);
        let path = parent.join(std::ffi::OsStr::from_bytes(original.to_bytes()));
        let date = deletion_date()?;
        let mut file = fd::open(dir, &name, libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
        let meta = file.metadata()?;
        let info = Self {
            dir: folder,
            name,
            key: (meta.dev(), meta.ino()),
        };
        let result = (|| {
            write!(file, "[Trash Info]\nPath=")?;
            for &byte in path.as_os_str().as_bytes() {
                if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
                    file.write_all(&[byte])?;
                } else {
                    write!(file, "%{byte:02X}")?;
                }
            }
            write!(file, "\nDeletionDate={date}\n")?;
            file.sync_all()?;
            dir.sync_all()
        })();
        if result.is_err() {
            let _ = info.remove();
        }
        result.map(|()| info)
    }

    fn check(&self) -> io::Result<()> {
        let stat = fd::stat(&self.dir, &self.name)?;
        if (stat.st_dev, stat.st_ino) != self.key
            || stat.st_mode & libc::S_IFMT != libc::S_IFREG
            || stat.st_uid != fd::uid()
            || stat.st_nlink != 1
        {
            return Err(fd::refused());
        }
        Ok(())
    }

    fn remove(&self) -> io::Result<()> {
        self.check()?;
        fd::remove(&self.dir, &self.name, false)?;
        self.dir.sync_all()
    }
}

#[cfg(target_os = "linux")]
fn deletion_date() -> io::Result<String> {
    let mut time = std::mem::MaybeUninit::<libc::tm>::uninit();
    let mut bytes = [0_u8; 32];
    // SAFETY: localtime_r initializes the caller-owned tm; strftime writes at
    // most the supplied length using a constant format.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        if now == -1 || libc::localtime_r(&now, time.as_mut_ptr()).is_null() {
            return Err(io::Error::last_os_error());
        }
        let len = libc::strftime(
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            c"%Y-%m-%dT%H:%M:%S".as_ptr(),
            time.as_ptr(),
        );
        if len == 0 {
            return Err(fd::refused());
        }
        Ok(String::from_utf8_lossy(&bytes[..len]).into_owned())
    }
}

struct Stage<'a> {
    parent: &'a File,
    parent_path: &'a Path,
    name: CString,
    dir: File,
    origin: File,
    retain: bool,
}

impl<'a> Stage<'a> {
    fn new(
        parent: &'a Pinned,
        parent_path: &'a Path,
        original: &Path,
        destination: &Path,
        expected: Key,
    ) -> io::Result<Self> {
        let name =
            CString::new(format!("{RECOVERY_PREFIX}{}", uuid::Uuid::new_v4())).expect("UUID");
        fd::make_dir(&parent.file, &name)?;
        let dir = fd::directory(&parent.file, &name)?;
        let key = private_directory(&dir)?;
        if key.0 != parent.key().0 {
            return Err(fd::refused());
        }
        let origin = fd::open(
            &dir,
            c"origin",
            libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY,
        )?;
        let mut stage = Self {
            parent: &parent.file,
            parent_path,
            name,
            dir,
            origin,
            retain: false,
        };
        write!(
            stage.origin,
            "Original: {}\nDestination: {}\nDevice: {}\nInode: {}\n",
            original.display(),
            destination.display(),
            expected.1,
            expected.2
        )?;
        stage.origin.sync_all()?;
        fd::sync_move(stage.parent, &stage.dir)?;
        Ok(stage)
    }

    fn verify(&self) -> io::Result<()> {
        if !still_names(self.parent, &self.name, &self.dir)
            || !still_names(&self.dir, c"origin", &self.origin)
        {
            return Err(fd::refused());
        }
        private_directory(&self.dir)?;
        Ok(())
    }

    fn path(&self) -> PathBuf {
        fd::current_path(&self.dir).unwrap_or_else(|_| join(self.parent_path, &self.name))
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if !self.retain {
            if still_names(&self.dir, c"origin", &self.origin) {
                let _ = fd::remove(&self.dir, c"origin", false);
                let _ = self.dir.sync_all();
            }
            if still_names(self.parent, &self.name, &self.dir) {
                let _ = fd::remove(self.parent, &self.name, true);
                let _ = self.parent.sync_all();
            }
        }
    }
}

pub(super) struct Receipt {
    location: PathBuf,
    trash_chain: Vec<Key>,
    files_key: Key,
    source: PathBuf,
    source_chain: Vec<Key>,
    original: CString,
    target: CString,
    #[cfg(target_os = "linux")]
    info: (u64, u64),
    expected: Node,
    held: File,
    _parent: File,
}

impl Receipt {
    // Production uses the platform's Trash UI. Fixtures exercise the exact
    // receipt rather than probing or acting on a user's Trash.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn restore(&self) -> io::Result<()> {
        let trash = Trash::open(&self.location, false)?;
        let source = Pinned::open(&self.source, false)?;
        if trash.root.chain != self.trash_chain
            || trash.files_key != self.files_key
            || source.chain != self.source_chain
        {
            return Err(fd::refused());
        }
        #[cfg(target_os = "linux")]
        let info = Info {
            dir: trash.info.try_clone()?,
            name: Info::name(&self.target),
            key: self.info,
        };
        #[cfg(target_os = "linux")]
        info.check()?;
        match fd::stat(&source.file, &self.original) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        }
        let mut stage = Stage::new(
            &source,
            &self.source,
            &trash.payload_path(&self.target),
            &join(&self.source, &self.original),
            self.expected.stamp.key,
        )?;
        let (file, _, stamp) = inspect(&trash.files, &self.target, self.files_key.0)?;
        if Stamp::new(&self.held, &self.held.metadata()?)? != stamp
            || Node::read(&file, stamp, &mut 0, 0)? != self.expected
        {
            return Err(fd::refused());
        }
        trash.root.recheck(&self.location)?;
        trash.verify_layout()?;
        source.recheck(&self.source)?;
        stage.verify()?;
        fd::rename(&trash.files, &self.target, &stage.dir, c"item")?;
        stage.retain = true;
        let mut staged = true;
        let restored = (|| {
            fd::sync_move(&trash.files, &stage.dir)?;
            let current = self.expected.after_rename(&stage.dir, c"item", &file)?;
            source.recheck(&self.source)?;
            fd::rename(&stage.dir, c"item", &source.file, &self.original)?;
            staged = false;
            let verify = || {
                source.recheck(&self.source)?;
                current.after_rename(&source.file, &self.original, &file)
            };
            if let Err(error) = verify() {
                if still_names(&source.file, &self.original, &file)
                    && fd::rename(&source.file, &self.original, &stage.dir, c"item").is_ok()
                    && fd::sync_move(&source.file, &stage.dir).is_ok()
                {
                    staged = true;
                }
                return Err(error);
            }
            fd::sync_move(&stage.dir, &source.file)?;
            #[cfg(target_os = "linux")]
            info.remove()?;
            stage.retain = false;
            Ok(())
        })();
        if restored.is_err()
            && staged
            && trash.root.recheck(&self.location).is_ok()
            && trash.verify_layout().is_ok()
            && fd::rename(&stage.dir, c"item", &trash.files, &self.target).is_ok()
            && fd::sync_move(&stage.dir, &trash.files).is_ok()
        {
            stage.retain = false;
        }
        restored
    }
}
