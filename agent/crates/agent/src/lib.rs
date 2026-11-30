mod collect;
mod config;
mod control;
mod downlink;
mod lifecycle;
#[cfg(any(windows, test))]
mod log_rotate;
mod public_ip;
mod queue;
mod reporting;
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
