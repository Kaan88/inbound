use super::*;
use std::{
    ffi::CString,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
    },
};

// Resolve all names against one directory even if an ancestor moves.
struct Directory(File);

fn leaf(path: &Path) -> io::Result<CString> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    Ok(CString::new(name.as_bytes())?)
}

impl Directory {
    fn open(&self, path: &Path, flags: i32) -> io::Result<File> {
        let name = leaf(path)?;
        let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        // SAFETY: the directory and C string live through openat.
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                flags,
                0o600 as libc::c_int,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful openat returns a new owned descriptor.
        let file = unsafe { File::from_raw_fd(fd) };
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Choose a regular JSON file."));
        }
        Ok(file)
    }

    fn move_new(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (leaf(from)?, leaf(to)?);
        let fd = self.0.as_raw_fd();
        // SAFETY: both names are live C strings relative to the held directory.
        // Missing kernel/filesystem support is an error; rename could clobber.
        let result = unsafe {
            #[cfg(target_os = "linux")]
            {
                libc::syscall(
                    libc::SYS_renameat2,
                    fd,
                    from.as_ptr(),
                    fd,
                    to.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            }
            #[cfg(target_os = "macos")]
            {
                libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL)
            }
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn check(&self, path: &Path, expected: &File) -> io::Result<File> {
        let file = self.open(path, libc::O_RDONLY)?;
        let a = file.metadata()?;
        let b = expected.metadata()?;
        if (a.dev(), a.ino()) != (b.dev(), b.ino()) {
            return Err(io::Error::other(
                "The export file changed. Review it again.",
            ));
        }
        Ok(file)
    }

    fn verify(&self, path: &Path, original: &Original) -> io::Result<()> {
        let file = self.check(path, &original.file)?;
        if <[u8; 32]>::from(Sha256::digest(contents(&file)?)) != original.digest {
            return Err(io::Error::other(
                "The export file changed. Review it again.",
            ));
        }
        Ok(())
    }
}

pub(in super::super) fn write(
    path: &str,
    expected: Stamp,
    bytes: &[u8],
) -> io::Result<Option<PathBuf>> {
    if bytes.len() > LIMIT {
        return Err(too_large());
    }
    if !local(path) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = Path::new(path);
    let dir = Directory(
        File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?,
    );
    // A peer in a shared non-sticky folder could swap the staging name.
    let mode = dir.0.metadata()?.mode();
    if mode & 0o022 != 0 && mode & 0o1000 == 0 {
        return Err(io::Error::other(
            "Choose a private folder for the download list.",
        ));
    }
    if let Some(original) = &expected {
        dir.verify(path, original)?;
    }
    let temp = path.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let mut file = dir.open(&temp, libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        let move_new = |from: &Path, to: &Path| {
            if from == temp {
                dir.check(from, &file)?;
            }
            dir.move_new(from, to)
        };
        let Some(original) = expected else {
            move_new(&temp, path)?;
            return Ok(None);
        };
        let backup = path.with_file_name(format!(
            "download-manager-list-{}.bak",
            uuid::Uuid::new_v4()
        ));
        publish(&temp, path, &backup, move_new, |moved| {
            dir.verify(moved, &original)
        })?;
        Ok(Some(backup))
    })();
    if result.is_err() && dir.check(&temp, &file).is_ok() {
        let name = leaf(&temp)?;
        // SAFETY: only the checked staging name, relative to the pinned folder.
        unsafe {
            libc::unlinkat(dir.0.as_raw_fd(), name.as_ptr(), 0);
        }
    }
    if result.is_ok() {
        dir.0.sync_all().map_err(|e| {
            io::Error::other(format!("List exported, but could not sync the folder: {e}"))
        })?;
    }
    result
}
