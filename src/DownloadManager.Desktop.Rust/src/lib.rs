//! Inbound desktop client. The Host owns jobs and all durable download state.
pub mod access;
pub mod add;
pub mod charts;
pub mod desktop;
#[cfg(windows)]
mod drag;
pub mod filters;
pub mod inspector;
pub mod ipc;
pub mod list;
pub mod overlay;
pub mod shell;
