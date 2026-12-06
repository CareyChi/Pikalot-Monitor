mod auto_update;
mod collect;
mod command;
mod config;
mod control;
mod data_stream;
mod downlink;
mod file_management;
#[path = "../../../../script/github.rs"]
mod github;
mod lifecycle;
#[cfg(any(windows, test))]
mod log_rotate;
pub mod manager_entry;
mod probe;
mod public_ip;
mod queue;
mod reporting;
mod terminal;
mod tls;
#[cfg(windows)]
mod windows_service;

pub use config::{AgentError, Config};
pub use control::{run, ControlHandler, Session};
pub use lifecycle::{run_uninstall_apply, run_update_apply, version_line};
pub use queue::{SendError, SendOutcome};
pub use reporting::Agent;
#[cfg(windows)]
pub use windows_service::run_service;
