//! Descriptor-relative operations. A name is never interpreted as a path here.
use std::{
    ffi::{CStr, CString},
    fs::{File, Metadata, OpenOptions},
    io,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd, IntoRawFd},
    },
    path::PathBuf,
};

#[cfg(target_os = "macos")]
use std::os::unix::ffi::OsStrExt;

pub(super) fn sync_move(from: &File, to: &File) -> io::Result<()> {
    to.sync_all()?;
    from.sync_all()
}

pub(super) fn current_path(dir: &File) -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    return std::fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    #[cfg(target_os = "macos")]
    {
        let mut path = [0_i8; libc::PATH_MAX as usize];
        // SAFETY: a live descriptor and a writable PATH_MAX buffer for fcntl.
        unsafe {
            status(libc::fcntl(
                dir.as_raw_fd(),
                libc::F_GETPATH,
                path.as_mut_ptr(),
            ))?;
            let bytes = CStr::from_ptr(path.as_ptr()).to_bytes();
            Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
        }
    }
}

pub(super) fn refused() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

pub(super) fn uid() -> u32 {
    // SAFETY: no arguments or preconditions.
    unsafe { libc::geteuid() }
}

pub(super) fn root() -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open("/")
}

pub(super) fn open(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY;
    // SAFETY: live directory descriptor and NUL-terminated name.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o600 as libc::c_int) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful openat transfers ownership of a fresh descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(super) fn directory(dir: &File, name: &CStr) -> io::Result<File> {
    open(dir, name, libc::O_RDONLY | libc::O_DIRECTORY)
}

pub(super) fn make_dir(dir: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: live directory descriptor and NUL-terminated name.
    status(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) })
}

pub(super) fn remove(dir: &File, name: &CStr, directory: bool) -> io::Result<()> {
    let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
    // SAFETY: used only for our own metadata or empty staging directories.
    status(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) })
}

pub(super) fn stat(dir: &File, name: &CStr) -> io::Result<libc::stat> {
    let mut stat = std::mem::MaybeUninit::uninit();
    // SAFETY: valid descriptor, name and output buffer. Never follows links.
    unsafe {
        status(libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ))?;
        Ok(stat.assume_init())
    }
}

pub(super) fn rename(from: &File, name: &CStr, to: &File, dest: &CStr) -> io::Result<()> {
    // SAFETY: both descriptors and both terminated single components are live.
    // Lack of kernel/filesystem support is a failure, never a replacing rename.
    unsafe {
        #[cfg(target_os = "linux")]
        let rc = libc::syscall(
            libc::SYS_renameat2,
            from.as_raw_fd(),
            name.as_ptr(),
            to.as_raw_fd(),
            dest.as_ptr(),
            libc::RENAME_NOREPLACE,
        );
        #[cfg(target_os = "macos")]
        let rc = libc::renameatx_np(
            from.as_raw_fd(),
            name.as_ptr(),
            to.as_raw_fd(),
            dest.as_ptr(),
            libc::RENAME_EXCL,
        );
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

pub(super) fn names(dir: &File, limit: usize) -> io::Result<Vec<CString>> {
    let file = directory(dir, c".")?;
    // SAFETY: fdopendir takes a live directory descriptor and owns it on success.
    let handle = unsafe { libc::fdopendir(file.as_raw_fd()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _ = file.into_raw_fd();
    struct Close(*mut libc::DIR);
    impl Drop for Close {
        fn drop(&mut self) {
            // SAFETY: owns this previously opened directory stream.
            unsafe { libc::closedir(self.0) };
        }
    }
    let handle = Close(handle);
    let mut names = Vec::new();
    loop {
        // SAFETY: thread-local errno and live stream. Copy the result before the
        // next readdir call invalidates the buffer.
        unsafe {
            #[cfg(target_os = "linux")]
            let errno = libc::__errno_location();
            #[cfg(target_os = "macos")]
            let errno = libc::__error();
            *errno = 0;
            let entry = libc::readdir(handle.0);
            if entry.is_null() {
                if *errno != 0 {
                    return Err(io::Error::last_os_error());
                }
                break;
            }
            let name = CStr::from_ptr((*entry).d_name.as_ptr());
            if name != c"." && name != c".." {
                if names.len() >= limit {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                names.push(name.to_owned());
            }
        }
    }
    names.sort();
    Ok(names)
}

pub(super) fn trusted(file: &File, meta: &Metadata, allow_sticky: bool) -> io::Result<()> {
    if (meta.uid() != uid() && meta.uid() != 0)
        || (meta.mode() & 0o022 != 0 && !(allow_sticky && meta.mode() & 0o1000 != 0))
    {
        return Err(refused());
    }
    #[cfg(target_os = "linux")]
    let _ = file; // POSIX ACL grants are bounded by the group mode bits.
    #[cfg(target_os = "macos")]
    no_acl_grants(file)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn no_acl_grants(file: &File) -> io::Result<()> {
    use libc::{c_int, c_void};
    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, acl_type: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, index: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
        fn acl_free(acl: *mut c_void) -> c_int;
    }
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    const ACL_FIRST_ENTRY: c_int = 0;
    const ACL_NEXT_ENTRY: c_int = -1;
    const ACL_EXTENDED_DENY: c_int = 2;
    // SAFETY: valid descriptor; the allocated ACL stays live throughout iteration.
    unsafe {
        let acl = acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED);
        if acl.is_null() {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(libc::ENOENT) {
                Ok(())
            } else {
                Err(error)
            };
        }
        let mut index = ACL_FIRST_ENTRY;
        let result = loop {
            let mut entry = std::ptr::null_mut();
            if acl_get_entry(acl, index, &mut entry) != 0 {
                let error = io::Error::last_os_error();
                break if error.raw_os_error() == Some(libc::ENOENT) {
                    Ok(())
                } else {
                    Err(error)
                };
            }
            let mut tag = 0;
            if acl_get_tag_type(entry, &mut tag) != 0 || tag != ACL_EXTENDED_DENY {
                break Err(refused());
            }
            index = ACL_NEXT_ENTRY;
        };
        acl_free(acl);
        result
    }
}

pub(super) fn mount(file: &File, meta: &Metadata) -> io::Result<u64> {
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: fstatfs fills the valid output buffer on success.
    let fs = unsafe {
        status(libc::fstatfs(file.as_raw_fd(), fs.as_mut_ptr()))?;
        fs.assume_init()
    };
    #[cfg(target_os = "linux")]
    {
        let _ = meta;
        // ext2/3/4, XFS, Btrfs, tmpfs, F2FS, Bcachefs. Filesystems with
        // unproven rename/identity semantics are outside this adapter.
        if !matches!(
            fs.f_type as u32,
            0xef53 | 0x58465342 | 0x9123683e | 0x01021994 | 0xf2f52010 | 0xca451a4e
        ) {
            return Err(refused());
        }
        let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
        // SAFETY: empty path addresses the held fd, not a fresh path lookup.
        let stat = unsafe {
            if libc::syscall(
                libc::SYS_statx,
                file.as_raw_fd(),
                c"".as_ptr(),
                libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
                libc::STATX_MNT_ID,
                stat.as_mut_ptr(),
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            stat.assume_init()
        };
        if stat.stx_mask & libc::STATX_MNT_ID == 0 {
            return Err(refused());
        }
        Ok(stat.stx_mnt_id)
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: f_fstypename is a NUL-terminated kernel filesystem name.
        let kind = unsafe { CStr::from_ptr(fs.f_fstypename.as_ptr()) };
        if fs.f_flags & libc::MNT_LOCAL as u32 == 0 || !matches!(kind.to_bytes(), b"apfs" | b"hfs")
        {
            return Err(refused());
        }
        Ok(meta.dev())
    }
}

fn status(rc: i32) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
