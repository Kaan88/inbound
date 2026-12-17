#[cfg(windows)]
pub(crate) mod events;
pub(crate) mod payload;

#[cfg(not(unix))]
pub(crate) fn root() -> std::io::Result<std::path::PathBuf> {
    let root = std::env::var_os("DOWNLOADMANAGER_DATA")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(|v| std::path::PathBuf::from(v).join("Inbound Download Manager"))
        })
        .filter(|p| p.is_absolute())
        .ok_or(std::io::ErrorKind::NotFound)?;
    Ok(root)
}

#[cfg(unix)]
#[path = "activation/unix.rs"]
pub(crate) mod events;

#[cfg(unix)]
fn uid() -> u32 {
    // SAFETY: geteuid has no arguments or preconditions.
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn private_dir(path: &std::path::Path, create: bool) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if create {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    let m = path.symlink_metadata()?;
    if !m.is_dir() || m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Inbound needs a private directory owned by the current user (mode 0700).",
        ));
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn root() -> std::io::Result<std::path::PathBuf> {
    use std::{
        env, fs, io,
        os::unix::fs::{DirBuilderExt, MetadataExt},
        path::{Component, PathBuf},
    };
    let root = env::var_os("DOWNLOADMANAGER_DATA")
        .filter(|v| !v.to_string_lossy().trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let home = || env::var_os("HOME").map(PathBuf::from);
            let base = if cfg!(target_os = "macos") {
                home()?.join("Library/Application Support")
            } else {
                env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| home().unwrap_or_default().join(".local/share"))
            };
            Some(base.join("Inbound Download Manager"))
        })
        .filter(|p| {
            p.is_absolute()
                && p.parent().is_some()
                && !p.components().any(|c| c == Component::ParentDir)
        })
        .ok_or(io::ErrorKind::InvalidInput)?;
    // Host-created data roots may be 0755. Never chmod an override or allow
    // another user to replace entries. The request subdirectory is private.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)?;
    let meta = root.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "Inbound requires an owned, non-symlink data directory without group or other write access. Check the owner and remove shared write permissions from {}.",
                root.display()
            ),
        ));
    }
    Ok(root)
}

// Packaged-app smoke test: only a separate, explicitly opted-in instance
// publishes a receipt. Never write a link or filename, or replace a file.
#[cfg(unix)]
pub(crate) fn review_smoke(input: &str) {
    use sha2::{Digest, Sha256};
    smoke_receipt(
        "torrent-review-smoke",
        &format!(
            "{} {:x}\n",
            std::process::id(),
            Sha256::digest(input.as_bytes())
        ),
    );
}

#[cfg(unix)]
pub(crate) fn smoke_receipt(name: &str, line: &str) {
    use std::{env, io::Write, os::unix::fs::OpenOptionsExt};
    if env::var("INBOUND_TORRENT_REVIEW_SMOKE").as_deref() != Ok("1")
        || !env::var("DOWNLOADMANAGER_INSTANCE").is_ok_and(|v| !v.trim().is_empty())
        || !env::var_os("DOWNLOADMANAGER_DATA")
            .is_some_and(|p| std::path::Path::new(&p).is_absolute())
    {
        return;
    }
    if let Ok(dir) = root()
        && let Ok(mut receipt) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(name))
    {
        let _ = receipt.write_all(line.as_bytes());
    }
}
