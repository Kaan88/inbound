#[cfg(windows)]
pub(crate) mod events;
pub(crate) mod payload;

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
