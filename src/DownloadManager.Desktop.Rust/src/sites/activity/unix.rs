use super::*;

pub(super) fn valid(path: &str) -> bool {
    path == "/"
        || path
            .strip_prefix('/')
            .is_some_and(|p| p.split('/').all(component))
}

#[cfg(unix)]
fn checked(path: &Path) -> Option<std::fs::Metadata> {
    if !valid(path.to_str()?) {
        return None;
    }
    // Reject symlinks from the root down before handing the path to the desktop.
    let mut prefix = std::path::PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        if prefix != path && !prefix.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return None;
        }
    }
    let meta = path.symlink_metadata().ok()?;
    (meta.is_file() || meta.is_dir()).then_some(meta)
}

#[cfg(unix)]
pub(super) fn shell(path: &str, reveal: bool, _: bool) -> bool {
    use mdshared_ui::platform;
    use std::os::unix::fs::PermissionsExt;

    let path = Path::new(path);
    let Some(meta) = checked(path) else {
        return false;
    };
    if meta.is_dir() || reveal {
        return platform::reveal_in_file_manager(path);
    }
    meta.permissions().mode() & 0o111 == 0
        && platform::open_file(
            path,
            &[
                "txt", "md", "log", "csv", "json", "pdf", "doc", "docx", "xls", "xlsx", "ppt",
                "pptx", "odt", "ods", "odp", "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif",
                "tiff", "heic", "mp3", "wav", "flac", "ogg", "m4a", "mp4", "mkv", "mov", "webm",
                "avi", "zip", "gz", "tar", "7z", "rar",
            ],
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn unix_check_rejects_links_missing_files_and_special_nodes() {
        use std::{fs, os::unix::fs::symlink};
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let file = dir.join("a.txt");
        assert!(checked(&file).is_none());
        fs::write(&file, "test").unwrap();
        assert!(checked(&file).unwrap().is_file());
        symlink(&file, dir.join("alias")).unwrap();
        symlink(&dir, dir.join("parent")).unwrap();
        assert!(checked(&dir.join("alias")).is_none());
        assert!(checked(&dir.join("parent/a.txt")).is_none());
        assert!(checked(Path::new("/dev/null")).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unix_targets_use_landed_names_and_preserve_case() {
        let mut t = json!({"direction":"download","state":"done","localFolder":"/Home/My Files/",
            "filesDone":1,"pickedCount":1,"picked":["Report"]});
        let f = json!({"state":"done","path":"Report","target":"Report (1).pdf"});
        assert_eq!(
            local_target(&t, None, std::slice::from_ref(&f), true).unwrap(),
            "/Home/My Files/Report (1).pdf"
        );
        assert_eq!(
            local_target(&t, Some(&f), &[], true).unwrap(),
            "/Home/My Files/Report (1).pdf"
        );
        t["direction"] = json!("upload");
        assert_eq!(
            local_target(&t, Some(&f), &[], true).unwrap(),
            "/Home/My Files/Report"
        );
        t["localFolder"] = json!("/");
        assert_eq!(local_target(&t, None, &[], true).unwrap(), "/Report");
    }

    #[test]
    fn unix_targets_reject_unsafe_or_unfinished_locations() {
        let mut t =
            json!({"direction":"download","state":"done","localFolder":"/inbox","filesDone":1});
        for path in ["../a", "/a", "a//b", "a/.", "a\\b", "x\nb", "a\u{202e}txt"] {
            let f = json!({"state":"done","target":path,"path":"a"});
            assert!(local_target(&t, Some(&f), &[], true).is_none());
        }
        for root in [
            "inbox",
            "//server/share",
            "//",
            "/inbox/../x",
            "/a/./b",
            "C:\\Inbox",
        ] {
            t["localFolder"] = json!(root);
            assert!(local_target(&t, None, &[], true).is_none());
        }
        t["localFolder"] = json!("/inbox");
        for state in ["running", "failed", "skipped", "canceled"] {
            let f = json!({"state":state,"path":"a"});
            assert!(!can_open(&t, Some(&f), true));
        }
        t["state"] = json!("running");
        assert!(!can_open(&t, None, true));
    }
}
