//! Unix directory descriptors survive renames. Rewalk the selected path before
//! staging and committing; keep every mutation relative to the original pin.
use super::{File, Path, Uuid, io, unsafe_char};
use std::{
    ffi::{CStr, CString},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
    },
};

pub(super) type Pins = File;

fn open_at(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    // SAFETY: live directory descriptor and terminated single component.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o600 as libc::c_int) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful openat returned a new owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(super) fn pin_folder(folder: &Path) -> io::Result<Pins> {
    let invalid = io::ErrorKind::InvalidInput;
    let raw = folder.to_str().ok_or(invalid)?;
    let rest = raw.strip_prefix('/').ok_or(invalid)?;
    if raw.contains('\\') || raw.chars().any(unsafe_char) {
        return Err(invalid.into());
    }
    let mut dir = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open("/")?;
    for component in rest.strip_suffix('/').unwrap_or(rest).split('/') {
        if matches!(component, "" | "." | "..") {
            return Err(invalid.into());
        }
        dir = open_at(
            &dir,
            &CString::new(component)?,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?;
    }
    // Protect the staging name between the identity check and rename/unlink.
    // Require a trusted owner and sticky protection in writable shared folders.
    let meta = dir.metadata()?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    if (meta.uid() != uid && meta.uid() != 0)
        || (meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn check_identity(actual: &File, expected: &File) -> io::Result<()> {
    let a = actual.metadata()?;
    let b = expected.metadata()?;
    if (a.dev(), a.ino()) != (b.dev(), b.ino()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

fn destination_name(dir: &File, path: &Path) -> io::Result<CString> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    check_identity(&pin_folder(parent)?, dir)?;
    let leaf = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    Ok(CString::new(leaf.as_bytes())?)
}

pub(super) fn absent(dir: &Pins, path: &Path) -> io::Result<()> {
    let name = destination_name(dir, path)?;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: valid output storage; even dangling links count as collisions.
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == 0 {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ENOENT) {
        Ok(())
    } else {
        Err(error)
    }
}

pub(super) struct Part {
    pub(super) file: File,
    dir: File,
    name: CString,
    published: bool,
}

impl Part {
    pub(super) fn create(dir: &Pins, _: &Path) -> io::Result<Self> {
        let dir = dir.try_clone()?;
        let name = CString::new(format!(".{}.part", Uuid::new_v4()))?;
        let file = open_at(&dir, &name, libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
        Ok(Self {
            file,
            dir,
            name,
            published: false,
        })
    }

    fn check_part(&self) -> io::Result<()> {
        let current = open_at(&self.dir, &self.name, libc::O_RDONLY)?;
        check_identity(&current, &self.file)?;
        let meta = current.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }

    pub(super) fn publish(&mut self, destination: &Path) -> io::Result<()> {
        let to = destination_name(&self.dir, destination)?;
        self.check_part()?;
        let fd = self.dir.as_raw_fd();
        // SAFETY: both names are live single components in the held directory.
        // Never fall back to replacing rename when exclusivity is unavailable.
        let rc = unsafe {
            #[cfg(target_os = "linux")]
            {
                libc::syscall(
                    libc::SYS_renameat2,
                    fd,
                    self.name.as_ptr(),
                    fd,
                    to.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            }
            #[cfg(target_os = "macos")]
            {
                libc::renameatx_np(fd, self.name.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL)
            }
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        self.published = true;
        self.dir.sync_all()
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.published && self.check_part().is_ok() {
            // SAFETY: only unlink the checked staging name in its pinned folder.
            unsafe {
                libc::unlinkat(self.dir.as_raw_fd(), self.name.as_ptr(), 0);
            }
        }
    }
}
