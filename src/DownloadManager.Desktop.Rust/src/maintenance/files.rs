use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub(super) fn default_path() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::{
            System::Com::CoTaskMemFree,
            UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
        };
        // The shell allocates this string; Documents may be redirected.
        unsafe {
            if let Ok(s) = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) {
                let path = s.to_string();
                CoTaskMemFree(Some(s.0.cast()));
                if let Ok(path) = path {
                    return format!("{path}\\download-manager-list.json");
                }
            }
        }
    }
    #[cfg(unix)]
    if let Some(home) = std::env::home_dir() {
        let documents = home.join("Documents");
        let dir = if documents.is_dir() { documents } else { home };
        if let Some(path) = dir
            .join("download-manager-list.json")
            .to_str()
            .filter(|s| local(s))
        {
            return path.to_owned();
        }
    }
    String::new()
}

#[cfg(unix)]
pub(super) fn local(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|rest| {
        !rest.contains('\\')
            && !rest.chars().any(char::is_control)
            && rest.split('/').all(|s| !matches!(s, "" | "." | ".."))
    })
}

#[cfg(not(unix))]
pub(super) fn local(path: &str) -> bool {
    windows_path(path)
}

fn windows_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'/' | b'\\')
        && !path.chars().any(char::is_control)
        && path[3..].split(['\\', '/']).all(|s| {
            !s.is_empty()
                && !s.ends_with(['.', ' '])
                && !s.contains([':', '*', '?', '"', '<', '>', '|'])
        })
}
pub(super) fn part(path: &str) -> bool {
    if !windows_path(path) {
        return false;
    }
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let Some(stem) = [".part", ".part.video", ".part.audio", ".part.mux.mp4"]
        .iter()
        .find_map(|s| name.strip_suffix(*s))
    else {
        return false;
    };
    stem.rsplit_once('.').is_some_and(|(name, id)| {
        !name.is_empty() && id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
    })
}

pub(super) const LIMIT: usize = 64 * 1024 * 1024;
fn too_large() -> io::Error {
    io::Error::other("The download list exceeds 64 MiB.")
}

// Bound the actual serialized UTF-8, including pretty-print whitespace and escaping.
struct Limited(Vec<u8>, usize);
impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > self.1 - self.0.len() {
            return Err(too_large());
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(super) fn encode(rows: &[serde_json::Value]) -> io::Result<Vec<u8>> {
    encode_with_limit(rows, LIMIT)
}
pub(super) fn encode_with_limit(rows: &[serde_json::Value], limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Limited(Vec::new(), limit);
    serde_json::to_writer_pretty(&mut bytes, rows).map_err(io::Error::other)?;
    Ok(bytes.0)
}

fn open(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
        };
        // Reject links and deny concurrent writers; allow the no-replace move.
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Choose a regular JSON file."));
    }
    Ok(file)
}
fn contents(file: &File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(too_large());
    }
    Ok(bytes)
}

pub(super) fn read(path: &str) -> io::Result<Vec<u8>> {
    contents(&open(Path::new(path))?)
}
pub(super) struct Original {
    // Pin the file ID across confirmation so it cannot be recycled.
    file: File,
    digest: [u8; 32],
}
pub(super) type Stamp = Option<Original>;
pub(super) fn stamp(path: &str) -> io::Result<Stamp> {
    match open(Path::new(path)) {
        Ok(file) => Ok(Some(Original {
            digest: Sha256::digest(contents(&file)?).into(),
            file,
        })),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
#[cfg(windows)]
fn identity(file: &File) -> io::Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: the File owns the handle; the API initializes info on success.
    unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let info = info.assume_init();
        Ok((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    }
}
#[cfg(windows)]
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both buffers remain live and NUL-terminated. Deliberately omit
    // MOVEFILE_REPLACE_EXISTING for backup, publication and rollback alike.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use unix::write;

// Keep the previous file, even on success. A second writer may have occupied
// the destination during the move: never remove it to make rollback possible.
pub(super) fn publish(
    temp: &Path,
    path: &Path,
    backup: &Path,
    mut move_new: impl FnMut(&Path, &Path) -> io::Result<()>,
    verify: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    move_new(path, backup)?;
    if let Err(error) = verify(backup).and_then(|()| move_new(temp, path)) {
        if let Err(restore) = move_new(backup, path) {
            return Err(io::Error::other(format!(
                "{error}\nCould not restore the previous file: {restore}\nBackup: {}",
                backup.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(windows)]
fn publish_temp(file: &File, path: &Path) -> io::Result<()> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };
    let wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if wide.len() > 32767 || wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let size = size_of::<FILE_RENAME_INFO>() + wide.len() * 2;
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: storage has pointer alignment and room for the trailing UTF-16
    // payload. Zero flags mean no replacement. The source is our open handle.
    unsafe {
        (*info).FileNameLength = (wide.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            wide.len(),
        );
        if SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            size as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(super) fn write(_: &str, _: Stamp, _: &[u8]) -> io::Result<Option<PathBuf>> {
    Err(io::Error::other(
        "Safe list export is unavailable on this platform.",
    ))
}

#[cfg(windows)]
pub(super) fn write(path: &str, expected: Stamp, bytes: &[u8]) -> io::Result<Option<PathBuf>> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FILE_GENERIC_WRITE, FileDispositionInfo,
        SetFileInformationByHandle,
    };
    if bytes.len() > LIMIT {
        return Err(too_large());
    }
    let path = Path::new(path);
    let temp = path.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let mut f = File::options()
        .create_new(true)
        .write(true)
        .access_mode(FILE_GENERIC_WRITE | DELETE)
        .share_mode(0)
        .open(&temp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        let Some(original) = expected else {
            publish_temp(&f, path)?;
            return Ok(None);
        };
        let backup = path.with_file_name(format!(
            "download-manager-list-{}.bak",
            uuid::Uuid::new_v4()
        ));
        let confirmed = identity(&original.file)?;
        publish(
            &temp,
            path,
            &backup,
            |from, to| {
                if from == temp {
                    publish_temp(&f, to)
                } else {
                    move_new(from, to)
                }
            },
            |moved| {
                let file = open(moved)?;
                if identity(&file)? != confirmed
                    || <[u8; 32]>::from(Sha256::digest(contents(&file)?)) != original.digest
                {
                    return Err(io::Error::other(
                        "The export file changed. Review it again.",
                    ));
                }
                Ok(())
            },
        )?;
        Ok(Some(backup))
    })();
    if result.is_err() {
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        // SAFETY: mark only the held, never-published temp file for deletion.
        unsafe {
            SetFileInformationByHandle(
                f.as_raw_handle(),
                FileDispositionInfo,
                (&raw const disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            );
        }
    }
    result
}
