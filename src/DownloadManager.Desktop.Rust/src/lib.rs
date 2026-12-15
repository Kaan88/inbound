//! Inbound desktop client. The Host owns jobs and all durable download state.
pub mod access;
pub mod activation;
pub mod add;
pub mod archive;
pub mod charts;
pub mod desktop;
#[cfg(windows)]
mod drag;
mod feedback;
mod field_input;
mod file_icons;
pub mod filters;
#[cfg(windows)]
mod floating;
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
