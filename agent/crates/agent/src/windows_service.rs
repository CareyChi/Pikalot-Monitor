use std::{ffi::OsString, sync::Arc, time::Duration};

use tokio::sync::watch;
use tracing_subscriber::{filter::dynamic_filter_fn, prelude::*};
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_dispatcher,
};

use crate::{
    control::run_with_shutdown,
    lifecycle::{default_config_dir, SERVICE_NAME},
    log_rotate::{RotatingWriter, MAX_LOG_FILES, MAX_LOG_SIZE},
    Agent, AgentError, Config,
};

define_windows_service!(ffi_service_main, service_main);

pub fn run_service() -> Result<(), AgentError> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)?;
    Ok(())
}

fn service_main(_arguments: Vec<OsString>) {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let status_slot: Arc<std::sync::Mutex<Option<ServiceStatusHandle>>> =
        Arc::new(std::sync::Mutex::new(None));
    let handler_slot = Arc::clone(&status_slot);

    let status_handle =
        match service_control_handler::register(SERVICE_NAME, move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = shutdown_tx.send(true);
                if let Some(handle) = *handler_slot.lock().unwrap() {
                    let _ = handle.set_service_status(service_status(
                        ServiceState::StopPending,
                        ServiceControlAccept::empty(),
                        ServiceExitCode::NO_ERROR,
                        Duration::from_secs(10),
                    ));
                }
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }) {
            Ok(handle) => handle,
            Err(_) => return,
        };
    *status_slot.lock().unwrap() = Some(status_handle);

    let _ = status_handle.set_service_status(service_status(
        ServiceState::StartPending,
        ServiceControlAccept::empty(),
        ServiceExitCode::NO_ERROR,
        Duration::from_secs(10),
    ));

    let exit_code = match run_service_body(status_handle, shutdown_rx) {
        Ok(()) => ServiceExitCode::NO_ERROR,
        Err(error) => {
            tracing::error!(%error, "Windows 服务运行失败");
            ServiceExitCode::ServiceSpecific(1)
        }
    };

    let _ = status_handle.set_service_status(service_status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        exit_code,
        Duration::ZERO,
    ));
}

fn run_service_body(
    status_handle: ServiceStatusHandle,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<(), AgentError> {
    let logs_dir = default_config_dir()?.join("logs");
    let writer = RotatingWriter::new(logs_dir, "agent.log", MAX_LOG_SIZE, MAX_LOG_FILES)?;
    let config = match Config::load(std::iter::empty()) {
        Ok(config) => config,
        Err(error) => {
            let _ = init_service_logging(writer, &Config::defaults());
            return Err(error);
        }
    };
    let _ = init_service_logging(writer, &config);
    crate::manager_entry::ensure_system_entry();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    status_handle.set_service_status(service_status(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        ServiceExitCode::NO_ERROR,
        Duration::ZERO,
    ))?;

    runtime.block_on(run_with_shutdown(config, Agent::default(), shutdown_rx));
    Ok(())
}

fn init_service_logging(writer: RotatingWriter, config: &Config) -> Result<(), AgentError> {
    let filter = config.log_filter();
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(writer)
                .with_filter(dynamic_filter_fn(move |metadata, _| filter(metadata))),
        )
        .try_init()?;
    Ok(())
}

fn service_status(
    current_state: ServiceState,
    controls_accepted: ServiceControlAccept,
    exit_code: ServiceExitCode,
    wait_hint: Duration,
) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state,
        controls_accepted,
        exit_code,
        checkpoint: 0,
        wait_hint,
        process_id: None,
    }
}
