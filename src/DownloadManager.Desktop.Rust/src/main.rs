#![cfg_attr(windows, windows_subsystem = "windows")]
use inbound_desktop::desktop::Desktop;
use mdshared_ui::{host, platform};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desktop = Desktop::default();
    desktop.dark = platform::system_is_dark();
    let config = host::Config::new("Inbound Download Manager")
        .size(1280., 800.)
        .min_size(700., 560.)
        .dark(desktop.dark);
    host::run(config, desktop)?;
    Ok(())
}
