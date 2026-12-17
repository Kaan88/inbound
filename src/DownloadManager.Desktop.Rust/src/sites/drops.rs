//! Explorer is a source on this PC, never a path on a managed Host.
use super::*;
use std::{fs, path::PathBuf};

const WRONG_HOST: &str =
    "This managed destination cannot guarantee an upload without replacing existing files.";
const STALE: &str = "The remote folder changed or is not ready. Drop again after it loads.";
const INVALID: &str = "Drag files or folders from a single folder on this PC.";
const ROOT: &str = "A whole drive or share can't be uploaded. Drag a folder on it.";
const LINK: &str = "Drag the original files or folders, not links or paths through links.";

#[derive(PartialEq)]
struct Listing {
    site: Value,
    path: String,
    listing_revision: String,
}

#[derive(Default)]
pub(super) struct Drops {
    drawn: Option<Listing>,
    rows: Vec<(usize, Value)>,
    pending: Option<Pending>,
}

struct Pending {
    listing: Listing,
    child: Option<String>,
    rx: mpsc::Receiver<Result<Pane, &'static str>>,
}

fn metadata(path: &Path) -> Result<fs::Metadata, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "A dropped item is no longer accessible.")?;
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
        return Err(LINK);
    }
    if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
        return Err(LINK);
    }
    Ok(meta)
}

fn source(paths: &[PathBuf]) -> Result<Pane, &'static str> {
    let first = paths.first().ok_or("Nothing was dropped.")?;
    let parent = first.parent().ok_or(ROOT)?;
    let mut pane = Pane {
        path: parent.to_str().ok_or(INVALID)?.to_owned(),
        ready: true,
        ..Pane::default()
    };
    // Check the literal components before Path normalizes away ".". Never
    // canonicalize: that would follow a junction before we could reject it.
    for path in paths {
        if !path.is_absolute() {
            return Err(INVALID);
        }
        let base = path.parent().ok_or(ROOT)?;
        if base != parent {
            return Err(INVALID);
        }
        let raw = path.to_str().ok_or(INVALID)?;
        #[cfg(windows)]
        let tail = {
            use std::path::{Component, Prefix};
            let Some(Component::Prefix(prefix)) = path.components().next() else {
                return Err(INVALID);
            };
            match prefix.kind() {
                Prefix::Disk(_) => &raw[3..],
                Prefix::UNC(server, share)
                    if [server, share]
                        .iter()
                        .all(|s| s.to_str().is_some_and(activity::component)) =>
                {
                    raw.get(prefix.as_os_str().len() + 1..).ok_or(ROOT)?
                }
                _ => return Err(INVALID),
            }
        };
        #[cfg(not(windows))]
        let tail = &raw[1..];
        if !tail
            .trim_end_matches(['/', '\\'])
            .split(['/', '\\'])
            .all(activity::component)
        {
            return Err(INVALID);
        }
    }
    // Walk root first, checking each ancestor before asking about its child.
    for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if !metadata(dir)?.is_dir() {
            return Err(INVALID);
        }
    }
    let mut seen = BTreeSet::new();
    for path in paths {
        let n = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
        if !seen.insert(n.to_uppercase()) {
            return Err("The drop contains duplicate names.");
        }
        let meta = metadata(&parent.join(n))?;
        pane.picked.insert(pane.items.len());
        pane.items
            .push(json!({"name":n,"isFolder":meta.is_dir(),"size":meta.len()}));
    }
    pane.total = pane.items.len();
    Ok(pane)
}

impl Sites {
    fn drop_listing(&self) -> Option<Listing> {
        let path = &self.remote.path;
        if !self.visible
            || self.modal()
            || self.has_second()
            || !self.enabled()
            || !self.remote.ready
            || self.pending.is_some()
            || !self.queue.is_empty()
            || self.opening.is_some()
            || self.id().is_empty()
            || !path.starts_with('/')
            || (path != "/" && !path[1..].split('/').all(leaf))
            || !self
                .sites
                .iter()
                .any(|s| s["id"] == self.id() && identity(s) == identity(&self.site))
        {
            return None;
        }
        Some(Listing {
            site: identity(&self.site),
            path: path.clone(),
            listing_revision: self.remote.listing.clone(),
        })
    }

    // Called immediately after painting the right pane, with its sorted,
    // filtered row order and the scroll offset clamped by Ui::pane.
    pub(super) fn draw_drop_rows(&mut self, visible: &[(usize, &str)]) {
        self.drops.drawn = self.drop_listing();
        self.drops.rows.clear();
        let count = ((self.grid_region(false).h - 145.) / 31.).floor().max(1.) as usize;
        for &(i, _) in visible.iter().skip(self.remote.scroll).take(count) {
            self.drops.rows.push((i, self.remote.items[i].clone()));
        }
    }

    pub(super) fn drop_pending(&self) -> bool {
        self.drops.pending.is_some()
    }

    pub(crate) fn explorer_drop(
        &mut self,
        paths: &[PathBuf],
        at: Option<(f32, f32)>,
        online: bool,
        managed: bool,
    ) {
        if self.modal() || self.drop_pending() {
            return;
        }
        if managed != self.managed() || (managed && self.device_limit() == 0) {
            self.notice = WRONG_HOST.into();
            return;
        }
        if !online || (!managed && !self.local_allowed()) {
            self.notice = "Connect to the Windows Host on this PC to upload Explorer files.".into();
            return;
        }
        let Some(listing) = self
            .drop_listing()
            .filter(|l| Some(l) == self.drops.drawn.as_ref())
        else {
            self.notice = STALE.into();
            return;
        };
        let b = self.grid_region(false);
        let Some((_, y)) =
            at.filter(|&(x, y)| b.contains(x, y) && y >= b.y + 113. && y < b.bottom() - 32.)
        else {
            self.notice = "Drop on a folder or empty space in the remote file list.".into();
            return;
        };
        let row = ((y - b.y - 113.) / 31.).floor() as usize;
        let child = if let Some((i, item)) = self.drops.rows.get(row) {
            if !self.remote.items.get(*i).is_some_and(|current| {
                name(current) == name(item) && folder(current) == folder(item)
            }) {
                self.notice = STALE.into();
                return;
            }
            if !folder(item) || !leaf(name(item)) {
                self.notice = "Drop on a remote folder, not a file.".into();
                return;
            }
            Some(name(item).to_owned())
        } else {
            None
        };
        if managed {
            if child.is_some() {
                self.notice = "Open the destination folder before uploading from this PC.".into();
            } else {
                self.review_device_files(paths);
            }
            return;
        }
        let (tx, rx) = mpsc::channel();
        let paths = paths.to_vec();
        std::thread::spawn(move || {
            let _ = tx.send(source(&paths));
        });
        self.drops.pending = Some(Pending { listing, child, rx });
        self.notice = "Checking dropped items…".into();
    }

    pub(super) fn poll_drop(&mut self) -> bool {
        let Some(pending) = self.drops.pending.take() else {
            return false;
        };
        if !self.local_allowed() || self.drop_listing().as_ref() != Some(&pending.listing) {
            self.notice = STALE.into();
            return true;
        }
        let source = match pending.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                self.drops.pending = Some(pending);
                return false;
            }
            Err(_) => Err("Checking dropped items was interrupted."),
            Ok(result) => result,
        };
        let source = match source {
            Ok(pane) => pane,
            Err(message) => {
                self.notice = message.into();
                return true;
            }
        };
        let child = if let Some(n) = pending.child {
            if !self.remote.items.iter().any(|v| folder(v) && name(v) == n) {
                self.notice = STALE.into();
                return true;
            }
            // The child has no listing. Flag it as incomplete so review offers
            // the default conflict policy, never matches against its parent.
            Some(Pane {
                path: join(&self.remote.path, &n),
                ready: true,
                total: 1,
                ..Pane::default()
            })
        } else {
            None
        };
        self.notice.clear();
        self.reset_dialog();
        let local = std::mem::replace(&mut self.local, source);
        let remote = child.map(|p| std::mem::replace(&mut self.remote, p));
        self.prepare_transfer("upload");
        self.local = local;
        if let Some(remote) = remote {
            self.remote = remote;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("inbound-drop-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let temp = Self(root);
            fs::write(temp.0.join("a.txt"), b"test").unwrap();
            fs::create_dir(temp.0.join("docs")).unwrap();
            temp
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn browser() -> Sites {
        let site = json!({"id":"a","host":"example.invalid","kind":"sftp"});
        let mut s = Sites {
            hello: json!({"hostKind":"windows","capabilities":["sites","folderPicker"]}),
            visible: true,
            sites: vec![site.clone()],
            site,
            ..Default::default()
        };
        s.remote.ready = true;
        s.remote.path = "/in".into();
        s.remote.listing = "listing-1".into();
        s.remote.items = vec![
            json!({"name":"a.txt"}),
            json!({"name":"child","isFolder":true}),
        ];
        s.remote.total = 2;
        s.regions[2] = Rect::new(300., 0., 320., 320.);
        s.draw_drop_rows(&[(1, ""), (0, "")]);
        s
    }

    fn finish(s: &mut Sites) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !s.poll_drop() {
            assert!(s.drop_pending() && std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn wide_pane_parent_is_not_an_explorer_drop_target() {
        let dir = Temp::new();
        let mut s = browser();
        s.regions[2].w = 600.;
        s.draw_drop_rows(&[(1, ""), (0, "")]);
        let files = [dir.0.join("a.txt")];
        // The wrapped header and parent occupy an extra 4 + 31 DIP.
        s.explorer_drop(&files, Some((350., 130.)), true, false);
        assert!(!s.drop_pending() && !s.modal() && s.queue.is_empty());
        s.explorer_drop(&files, Some((350., 160.)), true, false);
        finish(&mut s);
        assert_eq!(
            s.conflict.as_ref().unwrap().request["remoteFolder"],
            "/in/child"
        );
        assert!(s.queue.is_empty());
    }

    #[test]
    fn child_review_preserves_panes_and_requires_explicit_continue() {
        let dir = Temp::new();
        let mut s = browser();
        s.local.path = "unchanged".into();
        s.explorer_drop(
            &[dir.0.join("docs"), dir.0.join("a.txt")],
            Some((350., 120.)),
            true,
            false,
        );
        finish(&mut s);
        assert_eq!(s.local.path, "unchanged");
        assert_eq!(s.remote.path, "/in");
        let c = s.conflict.as_ref().unwrap();
        assert!(c.incomplete && c.pairs.is_empty());
        assert_eq!(
            c.request["names"],
            json!([{"name":"docs","isFolder":true},{"name":"a.txt","isFolder":false}])
        );
        assert!(s.queue.is_empty());
        s.transfer_action("continue");
        assert!(s.queue.is_empty());
        s.last_page = 0;
        s.transfer_action("continue");
        let (kind, request) = s.queue.pop_front().unwrap();
        assert_eq!(kind, "sites.transfer.start");
        assert_eq!(request["direction"], "upload");
        assert_eq!(request["remoteFolder"], "/in/child");
        assert_eq!(request["localFolder"], json!(dir.0));
    }

    #[test]
    fn whitespace_uses_current_conflicts_and_changed_endpoint_aborts_review() {
        let dir = Temp::new();
        let mut s = browser();
        s.explorer_drop(&[dir.0.join("a.txt")], Some((350., 215.)), true, false);
        finish(&mut s);
        let c = s.conflict.as_ref().unwrap();
        assert_eq!(c.request["remoteFolder"], "/in");
        assert_eq!(c.pairs.len(), 1);
        s.reply(
            "sites.changed",
            &json!({"sites":[{"id":"a","host":"other.invalid"}]}),
        );
        assert!(!s.modal() && s.queue.is_empty());
    }

    #[test]
    fn refuse_wrong_host_wrong_surface_and_stale_listing() {
        let mut s = browser();
        let at = Some((350., 120.));
        s.explorer_drop(&[], at, true, true);
        assert_eq!(s.notice, WRONG_HOST);
        s.hello["managed"] = json!(true);
        s.explorer_drop(&[], at, true, false);
        assert_eq!(s.notice, WRONG_HOST);
        s.hello["managed"] = json!(false);
        for point in [
            None,
            Some((12., 120.)),
            Some((350., 155.)),
            Some((350., 30.)),
        ] {
            s.explorer_drop(&[], point, true, false);
            assert!(!s.drop_pending());
        }
        s.remote.ready = false;
        s.explorer_drop(&[], at, true, false);
        assert!(!s.drop_pending());
        s.remote.ready = true;
        s.explorer_drop(&[], at, true, false);
        s.remote.listing = "listing-2".into();
        assert!(s.poll_drop());
        assert_eq!(s.notice, STALE);
        assert!(!s.modal() && s.queue.is_empty());
    }

    #[test]
    fn reject_whole_batch_on_invalid_paths() {
        let dir = Temp::new();
        let file = dir.0.join("a.txt");
        for other in [
            dir.0.join("missing"),
            dir.0.join("docs").join("a.txt"),
            file.clone(),
        ] {
            assert!(source(&[file.clone(), other]).is_err());
        }
        assert!(source(&[dir.0.join("docs").join("..").join("a.txt")]).is_err());
        assert_eq!(
            source(&[dir.0.ancestors().last().unwrap().to_owned()]).err(),
            Some(ROOT)
        );
        #[cfg(windows)]
        assert_eq!(
            source(&[PathBuf::from(r"\\example.invalid\share")]).err(),
            Some(ROOT)
        );
    }

    #[test]
    fn reject_link_and_traversal_through_link() {
        let dir = Temp::new();
        let link = dir.0.join("alias");
        let docs = dir.0.join("docs");
        fs::write(docs.join("file"), b"test").unwrap();
        #[cfg(windows)]
        {
            let result = std::process::Command::new("cmd.exe")
                .current_dir(&dir.0)
                .args(["/d", "/c", "mklink", "/J", "alias", "docs"])
                .output()
                .unwrap();
            assert!(result.status.success());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&docs, &link).unwrap();
        assert_eq!(source(&[link.join("file")]).err(), Some(LINK));
        assert_eq!(source(&[link]).err(), Some(LINK));
    }
}
