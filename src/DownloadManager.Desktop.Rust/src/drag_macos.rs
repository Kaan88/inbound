//! The caller consumes the row press before calling begin: AppKit may swallow
//! mouse-up, including when Escape cancels the drag.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::{CString, c_char, c_void};

unsafe extern "C" {
    fn inbound_begin_drag(view: *mut c_void, path: *const c_char) -> bool;
}

/// True means queued. The button, window and file must still match at dispatch.
pub(crate) fn begin(window: &impl HasWindowHandle, path: &str) -> bool {
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
        return false;
    };
    let Ok(path) = CString::new(path) else {
        return false;
    };
    // SAFETY: the borrowed handle keeps the NSView valid through this call.
    // The bridge copies the path and uses weak references to the view/window.
    unsafe { inbound_begin_drag(raw.ns_view.as_ptr(), path.as_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::fs::symlink,
        },
        path::Path,
    };

    unsafe extern "C" {
        fn inbound_drag_pin(path: *const c_char) -> i32;
        fn inbound_drag_matches(fd: i32, path: *const c_char) -> bool;
    }

    fn pin(path: &Path) -> Option<OwnedFd> {
        let path = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: the bridge returns a new descriptor or -1.
        let fd = unsafe { inbound_drag_pin(path.as_ptr()) };
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }

    #[test]
    fn drag_rejects_links_and_replaced_file_before_export() {
        // /var is normally a symlink; resolve only the fixture parent.
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let file = root.join("Türkçe #100%.txt");
        let link = root.join("link");
        fs::write(&file, b"original").unwrap();
        assert!(pin(&root).is_none());
        assert!(pin(&root.join(".").join(file.file_name().unwrap())).is_none());
        symlink(&root, &link).unwrap();
        assert!(pin(&link.join(file.file_name().unwrap())).is_none());
        fs::remove_file(&link).unwrap();
        symlink(&file, &link).unwrap();
        assert!(pin(&link).is_none());
        fs::remove_file(&link).unwrap();

        let fd = pin(&file).unwrap();
        let path = CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: fd and path remain live for each call.
        let matches = || unsafe { inbound_drag_matches(fd.as_raw_fd(), path.as_ptr()) };
        assert!(matches());
        fs::hard_link(&file, &link).unwrap();
        assert!(!matches());
        assert!(pin(&file).is_none());
        fs::remove_file(&link).unwrap();
        assert!(matches());
        fs::rename(&file, &link).unwrap();
        fs::write(&file, b"replacement").unwrap();
        assert!(!matches());
        fs::remove_dir_all(root).unwrap();
    }
}
