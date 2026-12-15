#![cfg_attr(windows, windows_subsystem = "windows")]
use inbound_desktop::desktop::Desktop;
use mdshared_ui::{host, platform};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(mut desktop) = Desktop::launch()? else {
        return Ok(());
    };
    desktop.dark = platform::system_is_dark();
    let config = host::Config::new("Inbound Download Manager")
        .file_drop_points(true)
        .size(1280., 800.)
        .min_size(700., 560.)
        .dark(desktop.dark);
    host::run(config, desktop)?;
    Ok(())
}
