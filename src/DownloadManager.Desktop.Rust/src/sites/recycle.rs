//! This PC only. No delete request or file identity crosses the Host boundary.
use super::*;
use std::{
    fs::{self, File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, PathBuf, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::*;

const STALE: &str = "Local selection changed or is inaccessible. Refresh This PC and review again.";
const UNSAFE: &str =
    "Choose ordinary files or folders on a local drive, without links or junctions.";
const REVIEW: &str = "localDeleteReview";
type Check<T> = Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Recycle,
    Permanent,
}

#[derive(PartialEq)]
struct Selection {
    site: Value,
    parent: PathBuf,
    rows: Vec<Value>,
}

struct Plan {
    mode: Mode,
    selection: Selection,
    tree: Vec<Entry>,
}

#[derive(Clone, PartialEq)]
struct Entry {
    path: PathBuf,
    id: Value,
    directory: bool,
}

enum Work {
    Review(Check<Plan>),
    Done(PathBuf, Check<()>),
}

#[derive(Default)]
pub(super) struct Recycle {
    pub(super) list_focus: bool,
    worker: Option<mpsc::Receiver<Work>>,
    review: Option<Plan>,
}

fn open(path: &Path, access: u32, share: u32) -> Check<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| STALE)
}

fn inspect(file: &File) -> Check<(Value, bool)> {
    use std::os::windows::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| STALE)?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !(meta.is_file() || meta.is_dir())
    {
        return Err(UNSAFE);
    }
    let mut info = std::mem::MaybeUninit::<FILE_ID_INFO>::uninit();
    // SAFETY: the borrowed handle remains open and the output buffer is exactly FILE_ID_INFO.
    let info = unsafe {
        if GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            info.as_mut_ptr().cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) == 0
        {
            return Err(STALE);
        }
        info.assume_init()
    };
    Ok((
        json!([
            info.VolumeSerialNumber,
            info.FileId.Identifier,
            meta.creation_time(),
            meta.last_write_time(),
            meta.len(),
            meta.file_attributes()
        ]),
        meta.is_dir(),
    ))
}

// Called on the listing thread. Unidentifiable items remain browsable but not deletable.
pub(super) fn stamp(path: &Path) -> Value {
    open(
        path,
        0,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
    .and_then(|f| inspect(&f))
    .map_or(Value::Null, |(id, _)| id)
}

fn valid_name(n: &str) -> bool {
    leaf(n)
        && !n.ends_with(['.', ' '])
        && !n.contains([':', '*', '?', '"', '<', '>', '|'])
        && !n.chars().any(char::is_control)
}

// Keep each ancestor open without delete sharing while walking and acting.
fn pin_parent(parent: &Path) -> Check<Vec<File>> {
    let Some(Component::Prefix(prefix)) = parent.components().next() else {
        return Err(UNSAFE);
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(UNSAFE);
    };
    let root = [letter as u16, 58, 92, 0];
    // SAFETY: root is a NUL-terminated drive root. Exclude mapped network drives too.
    if !parent.is_absolute() || !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
        return Err(UNSAFE);
    }
    let mut pins = Vec::new();
    for path in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if path.parent().is_some()
            && !path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(valid_name)
        {
            return Err(UNSAFE);
        }
        let file = open(
            path,
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
        )?;
        if !inspect(&file)?.1 {
            return Err(UNSAFE);
        }
        pins.push(file);
    }
    Ok(pins)
}

// Post-order, so permanent removal never asks the OS to recursively delete
// unreviewed children. Fail the entire review if any descendant is unreadable.
fn walk(path: PathBuf, tree: &mut Vec<Entry>, depth: usize) -> Check<()> {
    if depth > 128 || tree.len() >= 100_000 {
        return Err("Too many local items to review. Choose a smaller selection.");
    }
    // FILE_LIST_DIRECTORY and FILE_READ_DATA are the same bit. Attribute-only
    // handles do not participate in Windows' share-access checks.
    let file = open(
        &path,
        FILE_LIST_DIRECTORY,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    let (id, directory) = inspect(&file)?;
    if directory {
        let mut children = Vec::new();
        for item in fs::read_dir(&path).map_err(|_| STALE)? {
            let item = item.map_err(|_| STALE)?;
            if !item.file_name().to_str().is_some_and(valid_name) {
                return Err(UNSAFE);
            }
            children.push(item.path());
        }
        children.sort();
        for child in children {
            walk(child, tree, depth + 1)?;
        }
    }
    tree.push(Entry {
        path,
        id,
        directory,
    });
    Ok(())
}

impl Selection {
    fn snapshot(&self) -> Check<Vec<Entry>> {
        let mut tree = Vec::new();
        let mut seen = BTreeSet::new();
        for row in &self.rows {
            let n = name(row);
            let path = self.parent.join(n);
            if !valid_name(n)
                || path.to_str() != row["path"].as_str()
                || !seen.insert(n.to_uppercase())
            {
                return Err(UNSAFE);
            }
            walk(path, &mut tree, 0)?;
            let entry = tree.last().ok_or(STALE)?;
            if entry.id != row["localId"] || entry.directory != folder(row) {
                return Err(STALE);
            }
        }
        if tree.is_empty() {
            return Err(STALE);
        }
        Ok(tree)
    }
}

impl Plan {
    fn prepare(selection: Selection, mode: Mode) -> Check<Self> {
        let _pins = pin_parent(&selection.parent)?;
        let tree = selection.snapshot()?;
        Ok(Self {
            mode,
            selection,
            tree,
        })
    }

    fn execute(&self, recycle: impl FnOnce(&Plan) -> Check<()>) -> Check<()> {
        let _pins = pin_parent(&self.selection.parent)?;
        if self.selection.snapshot()? != self.tree {
            return Err(STALE);
        }
        match self.mode {
            Mode::Recycle => recycle(self),
            Mode::Permanent => {
                for (index, entry) in self.tree.iter().enumerate() {
                    if let Err(reason) = entry.remove() {
                        return Err(if index == 0 {
                            reason
                        } else {
                            "Permanent deletion stopped. Some items were already deleted. Check This PC."
                        });
                    }
                }
                Ok(())
            }
        }
    }
}

impl Entry {
    fn remove(&self) -> Check<()> {
        let _pins = pin_parent(self.path.parent().ok_or(UNSAFE)?)?;
        let file = open(&self.path, DELETE, FILE_SHARE_READ)?;
        let (id, directory) = inspect(&file)?;
        // Removing reviewed children changes the parent directory's timestamp.
        if directory != self.directory
            || id != self.id
                && !(directory && id[0] == self.id[0] && id[1] == self.id[1] && id[2] == self.id[2])
        {
            return Err(STALE);
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        // SAFETY: mark this exact checked handle, never a second lookup by name.
        if unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                (&raw const disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        } == 0
        {
            return Err("Windows could not permanently delete every selected item.");
        }
        Ok(())
    }
}

// Keep the real adapter type-checked in test builds. The UI uses a refusing
// substitute there, and fixture tests inject their own callback.
#[cfg_attr(test, allow(dead_code))]
mod shell {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };
    use windows::{
        Win32::{Foundation::E_ABORT, System::Com::*, UI::Shell::*},
        core::{Error, HRESULT, HSTRING, PCWSTR, Ref, Result as ComResult, implement},
    };
    const FAILED: &str = "Recycle cancelled or incomplete. Check This PC before retrying.";
    const RECYCLE: u32 = TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32;

    fn abort() -> Error {
        Error::from_hresult(E_ABORT)
    }

    fn source(item: Ref<IShellItem>) -> ComResult<PathBuf> {
        filesystem_path(item.ok()?)
    }

    fn filesystem_path(item: &IShellItem) -> ComResult<PathBuf> {
        // SAFETY: GetDisplayName supplies a task-allocated NUL-terminated string.
        unsafe {
            let raw = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            if raw.is_null() {
                return Err(abort());
            }
            let path = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            path.map(PathBuf::from).map_err(|_| abort())
        }
    }

    #[derive(Default)]
    pub(super) struct Progress {
        pending: BTreeMap<PathBuf, Vec<Entry>>,
        active: Option<(PathBuf, File)>,
        failed: bool,
    }

    impl Progress {
        pub(super) fn new(plan: &Plan) -> Check<Self> {
            let mut state = Self::default();
            let mut start = 0;
            for (i, entry) in plan.tree.iter().enumerate() {
                if entry.path.parent() == Some(&plan.selection.parent) {
                    state
                        .pending
                        .insert(entry.path.clone(), plan.tree[start..=i].to_vec());
                    start = i + 1;
                }
            }
            if start != plan.tree.len() || state.pending.len() != plan.selection.rows.len() {
                return Err(STALE);
            }
            Ok(state)
        }

        pub(super) fn before(&mut self, flags: u32, path: PathBuf) -> ComResult<()> {
            if self.failed || self.active.is_some() || flags & RECYCLE == 0 {
                self.failed = true;
                return Err(abort());
            }
            self.failed = true;
            let expected = self.pending.remove(&path).ok_or_else(abort)?;
            let mut current = Vec::new();
            walk(path.clone(), &mut current, 0).map_err(|_| abort())?;
            if current != expected {
                return Err(abort());
            }
            // Keep the checked source open against writers. Shell must be able
            // to rename it, so only the ancestor pins can deny delete sharing.
            let file = open(&path, FILE_READ_DATA, FILE_SHARE_READ | FILE_SHARE_DELETE)
                .map_err(|_| abort())?;
            let (id, _) = inspect(&file).map_err(|_| abort())?;
            if expected.last().is_none_or(|entry| entry.id != id) {
                return Err(abort());
            }
            self.active = Some((path, file));
            self.failed = false;
            Ok(())
        }

        pub(super) fn after(
            &mut self,
            flags: u32,
            path: PathBuf,
            hr: HRESULT,
            recycled: bool,
        ) -> ComResult<()> {
            if self.failed
                || flags & RECYCLE == 0
                // Windows 11 reports this success when it moved the item
                // as a unit. Still require a recycle receipt and exact source.
                || (hr.0 != 0 && hr != COPYENGINE_S_DONT_PROCESS_CHILDREN)
                || !recycled
                || self.active.take().is_none_or(|(active, _)| active != path)
            {
                self.failed = true;
                return Err(abort());
            }
            Ok(())
        }

        fn complete(&self) -> bool {
            !self.failed && self.active.is_none() && self.pending.is_empty()
        }
    }

    #[implement(IFileOperationProgressSink)]
    struct Sink(Arc<Mutex<Progress>>);

    type Item<'a> = Ref<'a, IShellItem>;

    // Only the live test arms this slot, on its own STA. Never search the bin.
    #[cfg(test)]
    thread_local! {
        static RECEIPT: std::cell::RefCell<Option<Vec<IShellItem>>> = const {
            std::cell::RefCell::new(None)
        };
    }

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn PreDeleteItem(&self, flags: u32, item: Item) -> ComResult<()> {
            let path = source(item)?;
            self.0.lock().map_err(|_| abort())?.before(flags, path)
        }
        fn PostDeleteItem(&self, flags: u32, item: Item, hr: HRESULT, bin: Item) -> ComResult<()> {
            #[cfg(test)]
            eprintln!(
                "Shell post-delete: flags={flags:x}, hr={:x}, receipt={}",
                hr.0,
                !bin.is_null()
            );
            let path = source(item)?;
            let result = self
                .0
                .lock()
                .map_err(|_| abort())?
                .after(flags, path, hr, !bin.is_null());
            #[cfg(test)]
            if result.is_ok() {
                RECEIPT.with_borrow_mut(|slot| {
                    if let Some(items) = slot {
                        items.push(bin.ok()?.clone());
                    }
                    Ok::<_, Error>(())
                })?;
            }
            result
        }
        fn StartOperations(&self) -> ComResult<()> {
            Ok(())
        }
        fn FinishOperations(&self, hr: HRESULT) -> ComResult<()> {
            if hr.0 != 0 {
                self.0.lock().map_err(|_| abort())?.failed = true;
            }
            hr.ok()
        }
        fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> ComResult<()> {
            Err(abort())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Item,
            _: &PCWSTR,
            _: HRESULT,
            _: Item,
        ) -> ComResult<()> {
            Err(abort())
        }
        fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> ComResult<()> {
            Err(abort())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Item,
            _: Item,
            _: &PCWSTR,
            _: HRESULT,
            _: Item,
        ) -> ComResult<()> {
            Err(abort())
        }
        fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> ComResult<()> {
            Err(abort())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Item,
            _: Item,
            _: &PCWSTR,
            _: HRESULT,
            _: Item,
        ) -> ComResult<()> {
            Err(abort())
        }
        fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> ComResult<()> {
            Err(abort())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Item,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Item,
        ) -> ComResult<()> {
            Err(abort())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> ComResult<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> ComResult<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> ComResult<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> ComResult<()> {
            Ok(())
        }
    }

    pub(super) fn run(plan: &Plan) -> Check<()> {
        let selection = &plan.selection;
        let progress = Arc::new(Mutex::new(Progress::new(plan)?));
        // SAFETY: fresh worker STA; all COM objects drop before CoUninitialize.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(|_| FAILED)?;
            let result = (|| {
                let op: IFileOperation =
                    CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
                        .map_err(|_| FAILED)?;
                op.SetOperationFlags(
                    FOFX_RECYCLEONDELETE
                        | FOFX_ADDUNDORECORD
                        | FOF_NO_CONNECTED_ELEMENTS
                        | FOF_WANTNUKEWARNING
                        | FOF_NOERRORUI
                        | FOFX_EARLYFAILURE,
                )
                .map_err(|_| FAILED)?;
                let sink: IFileOperationProgressSink = Sink(progress.clone()).into();
                let cookie = op.Advise(&sink).map_err(|_| FAILED)?;
                for row in &selection.rows {
                    let path = HSTRING::from(text(row, "path"));
                    let item: IShellItem =
                        SHCreateItemFromParsingName(&path, None).map_err(|_| FAILED)?;
                    op.DeleteItem(&item, None).map_err(|_| FAILED)?;
                }
                let performed = op.PerformOperations();
                op.Unadvise(cookie).map_err(|_| FAILED)?;
                performed.map_err(|_| FAILED)?;
                if !progress.lock().map_err(|_| FAILED)?.complete()
                    || op.GetAnyOperationsAborted().map_err(|_| FAILED)?.as_bool()
                    || selection
                        .rows
                        .iter()
                        .any(|row| !matches!(Path::new(text(row, "path")).try_exists(), Ok(false)))
                {
                    return Err(FAILED);
                }
                Ok(())
            })();
            CoUninitialize();
            result
        }
    }

    #[cfg(all(test, windows))]
    #[test]
    #[ignore = "real Windows Shell; requires INBOUND_LIVE_RECYCLE=1 on a disposable Windows profile"]
    fn live_shell_recycles_and_restores_exact_file() {
        use std::io::{Read, Write};

        assert_eq!(std::env::var("INBOUND_LIVE_RECYCLE").as_deref(), Ok("1"));
        let parent = std::env::temp_dir();
        let _pins = pin_parent(&parent).unwrap();
        let name = format!("inbound-recycle-{}.bin", uuid::Uuid::new_v4());
        let path = parent.join(&name);
        let bytes = uuid::Uuid::new_v4().into_bytes();
        let mut created = File::create_new(&path).unwrap();
        created.write_all(&bytes).unwrap();
        created.sync_all().unwrap();
        // Keep the original ID allocated across both renames, even on failure.
        let original = open(
            &path,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )
        .unwrap();
        assert_eq!(inspect(&created).unwrap(), inspect(&original).unwrap());
        drop(created);
        let (id, directory) = inspect(&original).unwrap();
        assert!(!directory);
        let selection = Selection {
            site: Value::Null,
            parent: parent.clone(),
            rows: vec![json!({"name":name,"path":path,"isFolder":false,"localId":id})],
        };
        let plan = Plan::prepare(selection, Mode::Recycle).unwrap();
        assert_eq!(plan.tree.len(), 1);

        // Balance run's nested initialization separately. Release the receipt
        // before leaving the apartment, including when an assertion fails.
        struct Sta;
        impl Drop for Sta {
            fn drop(&mut self) {
                drop(RECEIPT.take());
                // SAFETY: paired with successful initialization on this thread.
                unsafe { CoUninitialize() };
            }
        }
        // SAFETY: COM interfaces stay on this test thread within the STA.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let _sta = Sta;
        RECEIPT.set(Some(Vec::new()));
        plan.execute(run).unwrap();
        let items = RECEIPT.take().unwrap();
        let [item] = items.as_slice() else {
            panic!("expected exactly one successful Shell recycle receipt");
        };
        let recycled = filesystem_path(item).unwrap();
        let root = parent.ancestors().last().unwrap();
        let relative = recycled.strip_prefix(root).unwrap();
        assert_eq!(relative.components().count(), 3);
        assert!(
            relative
                .components()
                .next()
                .unwrap()
                .as_os_str()
                .to_str()
                .unwrap()
                .eq_ignore_ascii_case("$Recycle.Bin")
        );
        let verify = |p: &Path| {
            let mut file = open(p, FILE_READ_DATA, FILE_SHARE_READ | FILE_SHARE_DELETE).unwrap();
            let (actual, directory) = inspect(&file).unwrap();
            assert!(!directory);
            assert_eq!((&actual[0], &actual[1]), (&id[0], &id[1]));
            let mut contents = Vec::new();
            file.read_to_end(&mut contents).unwrap();
            assert_eq!(contents, bytes);
        };
        verify(&recycled);
        assert!(!path.try_exists().unwrap());
        // Move the returned namespace item itself, never a path-based substitute.
        // A racing destination must cause a rename or failure, never overwrite.
        // SAFETY: all interfaces and input strings live through the calls.
        unsafe {
            let dest: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(parent.to_str().unwrap()), None)
                    .unwrap();
            let op: IFileOperation =
                CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).unwrap();
            op.SetOperationFlags(
                FOF_RENAMEONCOLLISION
                    | FOF_NO_CONNECTED_ELEMENTS
                    | FOF_NOERRORUI
                    | FOFX_EARLYFAILURE,
            )
            .unwrap();
            op.MoveItem(item, &dest, &HSTRING::from(name.as_str()), None)
                .unwrap();
            op.PerformOperations().unwrap();
            assert!(!op.GetAnyOperationsAborted().unwrap().as_bool());
        }
        assert!(!recycled.try_exists().unwrap());
        verify(&path);
        // Leave the restored synthetic file in TEMP; no destructive cleanup.
    }
}

#[cfg(not(test))]
use shell::run as shell_recycle;

#[cfg(test)]
fn shell_recycle(_: &Plan) -> Check<()> {
    Err("Real Recycle Bin disabled in tests.")
}

impl Sites {
    pub(super) fn recycle_pending(&self) -> bool {
        self.recycle.worker.is_some()
    }

    pub(super) fn cancel_recycle_review(&mut self) {
        self.recycle.list_focus = false;
        self.recycle.review = None;
    }

    pub(super) fn can_delete_local(&self) -> bool {
        self.visible
            && !self.id().is_empty()
            && self.enabled()
            && self.two
            && self.local_allowed()
            && !self.has_second()
            && self.local.ready
            && self.local_rx.is_none()
            && !self.local_follow_pending()
            && !self.recycle_pending()
            && !self.local.picked.is_empty()
            && self.local.picked.iter().all(|&i| {
                self.local
                    .items
                    .get(i)
                    .is_some_and(|v| !v["localId"].is_null())
            })
    }

    fn local_selection(&self) -> Option<Selection> {
        self.can_delete_local().then(|| Selection {
            site: identity(&self.site),
            parent: self.local.path.clone().into(),
            rows: self
                .local
                .picked
                .iter()
                .map(|&i| self.local.items[i].clone())
                .collect(),
        })
    }

    fn recycle_worker(&mut self, job: impl FnOnce() -> Work + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.recycle.worker = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
    }

    pub(super) fn recycle_action(&mut self, id: &str) -> bool {
        if self.modal() {
            if id != "confirm" || !self.confirm.as_ref().is_some_and(|c| c.cmd.0 == REVIEW) {
                return false;
            }
            if self.dialog != Dialog::Confirm || self.page != self.last_page {
                return true;
            }
            let plan = self.recycle.review.take();
            self.reset_dialog();
            if let Some(plan) = plan
                && self.local_selection().as_ref() == Some(&plan.selection)
            {
                self.notice = "Updating This PC…".into();
                self.recycle_worker(move || {
                    let result = plan.execute(shell_recycle);
                    Work::Done(plan.selection.parent, result)
                });
            } else {
                self.notice = STALE.into();
            }
            return true;
        }
        let mode = match id {
            "localDelete" => Mode::Recycle,
            "localPermanent" => Mode::Permanent,
            _ => return false,
        };
        if let Some(selection) = self.local_selection() {
            self.notice = "Checking local selection…".into();
            self.recycle_worker(move || Work::Review(Plan::prepare(selection, mode)));
        } else {
            self.notice = STALE.into();
        }
        true
    }

    pub(super) fn poll_recycle(&mut self) -> bool {
        let Some(rx) = &self.recycle.worker else {
            return false;
        };
        let result = rx.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return false;
        }
        self.recycle.worker = None;
        match result {
            Ok(Work::Review(Ok(plan))) => {
                if self.modal()
                    || self.pending.is_some()
                    || self.local_selection().as_ref() != Some(&plan.selection)
                {
                    self.notice = STALE.into();
                    return true;
                }
                let (title, label) = match plan.mode {
                    Mode::Recycle => ("Move to Recycle Bin?", "Recycle"),
                    Mode::Permanent => (
                        "Permanently delete from This PC? No undo.",
                        "Delete forever",
                    ),
                };
                let mut lines = vec![format!(
                    "This PC only · {} items including folder contents.",
                    plan.tree.len()
                )];
                lines.extend(
                    plan.selection
                        .rows
                        .iter()
                        .map(|v| text(v, "path").to_owned()),
                );
                self.notice.clear();
                self.ask(title, lines, label, REVIEW, Value::Null);
                self.recycle.review = Some(plan);
            }
            Ok(Work::Done(parent, result)) => {
                if self.local_allowed()
                    && self.two
                    && !self.has_second()
                    && Path::new(&self.local.path) == parent
                {
                    self.read_local(&self.local.path.clone());
                }
                self.notice = result.err().unwrap_or("This PC updated.").into();
            }
            Ok(Work::Review(Err(msg))) => self.notice = msg.into(),
            Err(_) => self.notice = "Local operation interrupted. Refresh This PC.".into(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("inbound-local-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn selection(&self, names: &[&str]) -> Selection {
            Selection {
                site: Value::Null,
                parent: self.0.clone(),
                rows: names.iter().map(|n| {
                    let path = self.0.join(n);
                    json!({"name":n,"path":path,"isFolder":path.is_dir(),"localId":stamp(&path)})
                }).collect(),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sink_rejects_permanent_unreviewed_replaced_or_unconfirmed_items() {
        use windows::core::HRESULT;
        let dir = Fixture::new();
        let path = dir.0.join("one");
        fs::write(&path, b"1").unwrap();
        let plan = Plan::prepare(dir.selection(&["one"]), Mode::Recycle).unwrap();
        let fresh = || shell::Progress::new(&plan).unwrap();
        assert!(fresh().before(0, path.clone()).is_err());
        assert!(fresh().before(0x80, dir.0.join("unknown")).is_err());
        let mut accepted = fresh();
        accepted.before(0x80, path.clone()).unwrap();
        accepted
            .after(0x280, path.clone(), HRESULT(0x270008), true)
            .unwrap();
        for (flags, hr, bin) in [
            (0, 0, true),
            (0x80, -1, true),
            (0x80, 0, false),
            (0x280, 0x270008, false),
            (0x280, 1, true),
        ] {
            let mut sink = fresh();
            sink.before(0x80, path.clone()).unwrap();
            assert!(sink.after(flags, path.clone(), HRESULT(hr), bin).is_err());
        }
        fs::rename(&path, dir.0.join("previous")).unwrap();
        fs::write(&path, b"2").unwrap();
        assert!(fresh().before(0x80, path.clone()).is_err());
        assert_eq!(fs::read(path).unwrap(), b"2");
    }

    #[test]
    fn locked_second_item_reports_partial_permanent_deletion() {
        let dir = Fixture::new();
        for n in ["first", "locked"] {
            fs::write(dir.0.join(n), b"fixture").unwrap();
        }
        let plan = Plan::prepare(dir.selection(&["first", "locked"]), Mode::Permanent).unwrap();
        let _lock = open(&dir.0.join("locked"), FILE_READ_DATA, FILE_SHARE_READ).unwrap();
        let msg = plan.execute(|_| panic!()).unwrap_err();
        assert!(msg.contains("already deleted"));
        assert!(!dir.0.join("first").exists());
        assert!(dir.0.join("locked").exists());
    }

    #[test]
    fn recycle_failure_never_falls_back_and_same_size_replacement_is_stale() {
        let dir = Fixture::new();
        let path = dir.0.join("one");
        fs::write(&path, b"1").unwrap();
        let plan = Plan::prepare(dir.selection(&["one"]), Mode::Recycle).unwrap();
        assert_eq!(
            plan.execute(|_| Err("bin unavailable")),
            Err("bin unavailable")
        );
        assert_eq!(fs::read(&path).unwrap(), b"1");
        fs::rename(&path, dir.0.join("old")).unwrap();
        fs::write(&path, b"2").unwrap();
        assert_eq!(
            plan.execute(|_| panic!("stale selection reached shell")),
            Err(STALE)
        );
        assert_eq!(fs::read(&path).unwrap(), b"2");
    }

    #[test]
    fn whole_tree_preflight_then_permanent_only_inside_reviewed_selection() {
        let dir = Fixture::new();
        let folder = dir.0.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("one"), b"1").unwrap();
        fs::write(dir.0.join("first"), b"2").unwrap();
        fs::write(dir.0.join("keep"), b"3").unwrap();
        let prepare =
            || Plan::prepare(dir.selection(&["first", "folder"]), Mode::Permanent).unwrap();
        let stale = prepare();
        fs::write(folder.join("two"), b"4").unwrap();
        assert!(stale.execute(|_| panic!()).is_err());
        assert!(dir.0.join("first").exists());
        prepare().execute(|_| panic!()).unwrap();
        assert!(!folder.exists() && !dir.0.join("first").exists());
        assert_eq!(fs::read(dir.0.join("keep")).unwrap(), b"3");
    }

    #[test]
    fn refuse_forged_path_traversal_and_reparse_descendant() {
        let dir = Fixture::new();
        let folder = dir.0.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(dir.0.join("keep"), b"3").unwrap();
        let mut forged = dir.selection(&["folder"]);
        forged.rows[0]["path"] = json!(dir.0.join("keep"));
        assert!(Plan::prepare(forged, Mode::Recycle).is_err());
        let mut traversal = dir.selection(&["folder"]);
        traversal.rows[0]["name"] = json!("..");
        assert!(Plan::prepare(traversal, Mode::Permanent).is_err());
        if std::os::windows::fs::symlink_file(dir.0.join("keep"), folder.join("link")).is_ok() {
            assert!(Plan::prepare(dir.selection(&["folder"]), Mode::Permanent).is_err());
        }
    }
}
