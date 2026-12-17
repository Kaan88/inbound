//! Inbound desktop client. The Host owns jobs and all durable download state.
/// Both macOS and Linux use the Unix desktop Host. A managed machine
/// cannot grant local privileges by advertising a desktop Host kind.
fn local_desktop(hello: &serde_json::Value) -> bool {
    hello["managed"] != true
        && (hello["hostKind"] == "windows" || cfg!(unix) && hello["hostKind"] == "linux")
}

pub mod access;
pub mod activation;
pub mod add;
pub mod archive;
pub mod charts;
pub mod desktop;
#[cfg(windows)]
mod drag;
#[cfg(target_os = "macos")]
#[path = "drag_macos.rs"]
mod drag;
#[cfg(target_os = "linux")]
#[path = "drag_x11.rs"]
mod drag;
mod feedback;
mod field_input;
mod file_icons;
pub mod filters;
mod floating;
#[cfg(unix)]
pub use floating::run_floating_helper;
pub mod info;
pub mod inspector;
pub mod intake;
pub mod ipc;
pub mod job_tools;
pub mod list;
pub mod maintenance;
mod menu_bar;
pub mod options;
pub mod overlay;
pub mod properties;
pub mod provider;
pub mod queues;
mod scrollbar;
pub mod servers;
pub mod settings_model;
pub mod shell;
pub mod sites;
pub mod updates;
pub mod workspace;
