//! Keep .NET's user and instance scoping authoritative. Do not scan for sockets.
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tokio::net::UnixStream;
pub(crate) fn host_path() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let root = exe
        .parent()
        .and_then(Path::parent)
        .ok_or(io::ErrorKind::NotFound)?;
    #[cfg(target_os = "macos")]
    let root = root.join("host");
    Ok(root.join("inbound-host"))
}
pub(super) fn path() -> io::Result<String> {
    let result = std::process::Command::new(host_path()?)
        .arg("--desktop-socket")
        .output()?;
    if !result.status.success() {
        return Err(super::invalid());
    }
    let raw = String::from_utf8(result.stdout).map_err(|_| super::invalid())?;
    let path = raw.trim_end_matches(['\r', '\n']);
    if !Path::new(path).is_absolute() || path.contains(['\r', '\n']) {
        return Err(super::invalid());
    }
    if !path.ends_with(".sock") {
        return Err(super::invalid());
    }
    Ok(path.to_owned())
}
fn verify_directory(dir: &Path, uid: u32) -> io::Result<()> {
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
pub(super) async fn open(name: &str) -> io::Result<UnixStream> {
    let path = PathBuf::from(name);
    // SAFETY: geteuid has no parameters and returns the process effective UID.
    let uid = unsafe { libc::geteuid() };
    verify_directory(path.parent().ok_or_else(super::invalid)?, uid)?;
    let pipe = UnixStream::connect(path).await?;
    if pipe.peer_cred()?.uid() != uid {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(pipe)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, symlink};
    #[test]
    fn socket_directory_must_be_private_owned_and_not_a_link() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .unwrap();
        let uid = root.metadata().unwrap().uid();
        verify_directory(&root, uid).unwrap();
        assert!(verify_directory(&root, uid.wrapping_add(1)).is_err());
        symlink(&root, root.join("link")).unwrap();
        assert!(verify_directory(&root.join("link"), uid).is_err());
        std::fs::remove_file(root.join("link")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
