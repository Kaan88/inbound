#![cfg(any(target_os = "linux", target_os = "macos"))]

#[path = "../src/sites/recycle/unix.rs"]
mod unix;

use std::{
    cell::Cell,
    fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{self, Command},
};
use unix::{MovePoint, Reviewed, inspect_listing};

fn stamp(path: &Path) -> io::Result<unix::Stamp> {
    inspect_listing(path).map(|(_, stamp)| stamp)
}

fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

fn write_fixture(path: impl AsRef<Path>, bytes: &[u8]) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

struct Fixture {
    root: PathBuf,
    source: PathBuf,
    trash: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        // macOS reports TMPDIR through /var, which is itself a symlink.
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("inbound-trash-test-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let source = root.join("source");
        private_dir(&source).unwrap();
        let trash = root.join("Trash");
        Self {
            root,
            source,
            trash,
        }
    }

    fn review(&self, names: &[&str]) -> Reviewed {
        Reviewed::prepare(&self.source, rows(&self.source, names)).unwrap()
    }

    fn payloads(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        return self.trash.join("files");
        #[cfg(target_os = "macos")]
        return self.trash.clone();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

fn rows(parent: &Path, names: &[&str]) -> Vec<(String, [u64; 9], bool)> {
    names
        .iter()
        .map(|name| {
            let id = stamp(&parent.join(name)).unwrap();
            (name.to_string(), id.listing_id(), id.directory())
        })
        .collect()
}

#[test]
fn exact_tree_recycles_and_restores_without_touching_neighbors() {
    let f = Fixture::new();
    let selected = f.source.join("résumé 100%.zip");
    write_fixture(&selected, b"original").unwrap();
    let (original, listed) = inspect_listing(&selected).unwrap();
    assert_eq!(listed.listing_id()[2], original.ino());
    assert_eq!(listed.listing_id()[4], original.len());
    let folder = f.source.join("folder");
    private_dir(&folder).unwrap();
    write_fixture(folder.join("child"), b"nested").unwrap();
    write_fixture(f.source.join("keep"), b"keep").unwrap();
    let plan = f.review(&["résumé 100%.zip", "folder"]);
    assert_eq!(plan.item_count(), 3);
    let receipts = plan.recycle(&f.trash).unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(!selected.exists() && !folder.exists());
    let moved = f.payloads().join(selected.file_name().unwrap());
    assert_eq!(fs::read(&moved).unwrap(), b"original");
    assert_eq!(moved.metadata().unwrap().ino(), original.ino());
    #[cfg(target_os = "linux")]
    {
        let info = fs::read_to_string(f.trash.join("info/résumé 100%.zip.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"));
        assert!(info.contains("/source/r%C3%A9sum%C3%A9%20100%25.zip\nDeletionDate="));
    }

    write_fixture(&selected, b"collision").unwrap();
    assert!(receipts[0].restore().is_err());
    assert_eq!(fs::read(&selected).unwrap(), b"collision");
    assert_eq!(fs::read(&moved).unwrap(), b"original");
    fs::remove_file(&selected).unwrap();
    for receipt in &receipts {
        receipt.restore().unwrap();
    }
    assert_eq!(selected.metadata().unwrap().ino(), original.ino());
    assert_eq!(fs::read(&selected).unwrap(), b"original");
    assert_eq!(fs::read(folder.join("child")).unwrap(), b"nested");
    assert_eq!(fs::read(f.source.join("keep")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(f.payloads()).unwrap().count(), 0);
    #[cfg(target_os = "linux")]
    assert_eq!(fs::read_dir(f.trash.join("info")).unwrap().count(), 0);
}

#[test]
fn preflight_rejects_a_changed_tree_or_replacement_before_moving_any_item() {
    let f = Fixture::new();
    let first = f.source.join("first");
    let folder = f.source.join("folder");
    write_fixture(&first, b"1").unwrap();
    private_dir(&folder).unwrap();
    write_fixture(folder.join("child"), b"1").unwrap();

    let changed = f.review(&["first", "folder"]);
    write_fixture(folder.join("late"), b"1").unwrap();
    assert!(changed.recycle(&f.trash).is_err());
    assert!(first.exists());
    assert!(!f.trash.exists());

    let replaced = f.review(&["first", "folder"]);
    fs::rename(&first, f.source.join("old")).unwrap();
    write_fixture(&first, b"2").unwrap();
    assert!(replaced.recycle(&f.trash).is_err());
    assert_eq!(fs::read(&first).unwrap(), b"2");
    assert_eq!(fs::read(f.source.join("old")).unwrap(), b"1");
    assert!(!f.trash.exists());
}

#[test]
fn unsafe_links_and_redirected_parents_are_refused() {
    let f = Fixture::new();
    let outside = f.root.join("outside");
    private_dir(&outside).unwrap();
    write_fixture(outside.join("item"), b"untouched").unwrap();
    write_fixture(f.source.join("item"), b"private").unwrap();
    let plan = f.review(&["item"]);

    symlink(&outside, &f.trash).unwrap();
    assert!(plan.recycle(&f.trash).is_err());
    fs::remove_file(&f.trash).unwrap();

    fs::rename(&f.source, f.root.join("old-source")).unwrap();
    symlink(&outside, &f.source).unwrap();
    assert!(plan.recycle(&f.trash).is_err());
    assert!(stamp(&f.source.join("item")).is_err());
    assert_eq!(fs::read(outside.join("item")).unwrap(), b"untouched");
    assert_eq!(
        fs::read(f.root.join("old-source/item")).unwrap(),
        b"private"
    );
}

#[test]
fn forged_names_special_descendants_and_nonprivate_storage_fail_closed() {
    let f = Fixture::new();
    let item = f.source.join("item");
    write_fixture(&item, b"fixture").unwrap();
    let id = stamp(&item).unwrap().listing_id();
    for bad_name in ["..", ".", "folder/../item", "/item"] {
        assert!(Reviewed::prepare(&f.source, [(bad_name.into(), id, false)]).is_err());
    }
    fs::hard_link(&item, f.source.join("alias")).unwrap();
    assert!(stamp(&item).is_err());
    fs::remove_file(f.source.join("alias")).unwrap();
    let folder = f.source.join("folder");
    private_dir(&folder).unwrap();
    symlink(&item, folder.join("link")).unwrap();
    assert!(Reviewed::prepare(&f.source, rows(&f.source, &["folder"])).is_err());

    private_dir(&f.trash).unwrap();
    fs::set_permissions(&f.trash, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(f.review(&["item"]).recycle(&f.trash).is_err());
    assert_eq!(fs::read(&item).unwrap(), b"fixture");
    assert_eq!(fs::read_dir(&f.trash).unwrap().count(), 0);
}

#[test]
fn receipt_refuses_replaced_payload_or_recreated_original_parent() {
    let f = Fixture::new();
    let item = f.source.join("item");
    write_fixture(&item, b"fixture").unwrap();
    let original = f.review(&["item"]).recycle(&f.trash).unwrap();
    let payload = f.payloads().join("item");
    fs::rename(&payload, f.payloads().join("retained")).unwrap();
    write_fixture(&payload, b"changed").unwrap();
    assert!(original[0].restore().is_err());
    assert!(!item.exists());
    assert_eq!(fs::read(&payload).unwrap(), b"changed");

    write_fixture(&item, b"second").unwrap();
    let second = f.review(&["item"]).recycle(&f.trash).unwrap();
    fs::rename(&f.source, f.root.join("old-source")).unwrap();
    private_dir(&f.source).unwrap();
    assert!(second[0].restore().is_err());
    assert!(!item.exists());
    assert_eq!(fs::read(&payload).unwrap(), b"changed");
}

#[test]
fn refuse_trash_inside_selected_tree_before_creating_anything() {
    let f = Fixture::new();
    let folder = f.source.join("folder");
    private_dir(&folder).unwrap();
    let trash = folder.join("nested/Trash");
    assert!(f.review(&["folder"]).recycle(&trash).is_err());
    assert!(folder.exists());
    assert!(!folder.join("nested").exists());
}

#[test]
fn source_swap_at_last_lookup_is_rolled_back_without_publishing_the_replacement() {
    let f = Fixture::new();
    let item = f.source.join("item");
    write_fixture(&item, b"reviewed").unwrap();
    let old = f.source.join("old");
    let reviewed = f.review(&["item"]);
    let result = reviewed.recycle_with(&f.trash, |point| {
        if point == MovePoint::BeforeStage {
            fs::rename(&item, &old)?;
            write_fixture(&item, b"replacement")?;
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&item).unwrap(), b"replacement");
    assert_eq!(fs::read(&old).unwrap(), b"reviewed");
    assert_eq!(fs::read_dir(f.payloads()).unwrap().count(), 0);
}

#[test]
fn racing_trash_destination_is_never_overwritten_and_source_is_restored() {
    let f = Fixture::new();
    let item = f.source.join("item");
    write_fixture(&item, b"reviewed").unwrap();
    let plan = f.review(&["item"]);
    let target = f.payloads().join("item");
    assert!(
        plan.recycle_with(&f.trash, |point| {
            if point == MovePoint::BeforePublish {
                write_fixture(&target, b"collision")?;
            }
            Ok(())
        })
        .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), b"collision");
    assert_eq!(fs::read(&item).unwrap(), b"reviewed");
}

fn recovery_folders(source: &Path) -> Vec<PathBuf> {
    fs::read_dir(source)
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.unwrap();
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".inbound-recovery-")
                .then(|| entry.path())
        })
        .collect()
}

#[test]
fn blocked_rollback_retains_payload_and_reports_precise_folder_and_partial_success() {
    let f = Fixture::new();
    let first = f.source.join("first");
    let second = f.source.join("second");
    write_fixture(&first, b"first selection").unwrap();
    write_fixture(&second, b"second selection").unwrap();
    let target = f.payloads().join("second");
    let moved = Cell::new(0);
    let plan = f.review(&["first", "second"]);
    let result = plan.recycle_with(&f.trash, |point| {
        if point == MovePoint::BeforePublish {
            moved.set(moved.get() + 1);
            if moved.get() == 2 {
                write_fixture(&target, b"trash collision")?;
                write_fixture(&second, b"source collision")?;
            }
        }
        Ok(())
    });
    let error = result.err().unwrap().to_string();
    let [recovery] = recovery_folders(&f.source)
        .try_into()
        .expect("one recovery folder");
    let recovery: PathBuf = recovery;
    assert!(error.contains("Confirmed 1 of 2 selected items moved"));
    assert!(error.contains(&format!("Recovery folder: {}", recovery.display())));
    assert!(stamp(&recovery).is_err());
    assert!(stamp(&recovery.join("item")).is_err());
    assert_eq!(
        fs::read(recovery.join("item")).unwrap(),
        b"second selection"
    );
    let origin = fs::read_to_string(recovery.join("origin")).unwrap();
    assert!(origin.contains(&format!("Original: {}\n", second.display())));
    assert!(origin.contains(&format!("Destination: {}\n", target.display())));
    assert_eq!(fs::read(&second).unwrap(), b"source collision");
    assert_eq!(fs::read(&target).unwrap(), b"trash collision");
    assert!(!first.exists());
    assert_eq!(
        fs::read(f.payloads().join("first")).unwrap(),
        b"first selection"
    );
    assert!(recovery_folders(&f.trash).is_empty());
}

const INTERRUPT_FIXTURE: &str = "INBOUND_TEST_TRASH_INTERRUPTION_FIXTURE";
const INTERRUPTED: i32 = 77;

#[test]
fn process_exit_after_staging_leaves_payload_and_recovery_record_outside_trash() {
    let f = Fixture::new();
    write_fixture(f.source.join("item"), b"interrupted payload").unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "exit_after_staging_child"])
        .env(INTERRUPT_FIXTURE, &f.root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(INTERRUPTED));
    let [recovery] = recovery_folders(&f.source)
        .try_into()
        .expect("one recovery folder");
    let recovery: PathBuf = recovery;
    assert!(!f.source.join("item").exists());
    assert!(!f.payloads().join("item").exists());
    #[cfg(target_os = "linux")]
    assert_eq!(fs::read_dir(f.trash.join("info")).unwrap().count(), 0);
    assert_eq!(
        fs::read(recovery.join("item")).unwrap(),
        b"interrupted payload"
    );
    let origin = fs::read_to_string(recovery.join("origin")).unwrap();
    assert!(origin.contains(&format!("Original: {}\n", f.source.join("item").display())));
    assert!(origin.contains(&format!(
        "Destination: {}\n",
        f.payloads().join("item").display()
    )));
    assert!(recovery_folders(&f.trash).is_empty());
}

#[test]
#[ignore = "subprocess helper; run by the interruption fixture"]
fn exit_after_staging_child() {
    let root = PathBuf::from(std::env::var_os(INTERRUPT_FIXTURE).unwrap());
    let temp = std::env::temp_dir().canonicalize().unwrap();
    assert_eq!(root.parent(), Some(temp.as_path()));
    assert_eq!(root.canonicalize().unwrap(), root);
    let token = root
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("inbound-trash-test-")
        .unwrap();
    uuid::Uuid::parse_str(token).unwrap();
    let source = root.join("source");
    assert_eq!(
        fs::read(source.join("item")).unwrap(),
        b"interrupted payload"
    );
    let plan = Reviewed::prepare(&source, rows(&source, &["item"])).unwrap();
    let _ = plan.recycle_with(&root.join("Trash"), |point| {
        if point == MovePoint::AfterStage {
            process::exit(INTERRUPTED);
        }
        Ok(())
    });
    panic!("staging did not reach the interruption point");
}
