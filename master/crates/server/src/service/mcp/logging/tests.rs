use std::process::Command;
use tracing::Level;

const PRIVATE: &str = "P5_RMCP_PRIVATE_PAYLOAD";

fn capture(name: &str, level: Level, action: impl FnOnce()) -> Option<String> {
    const CHILD: &str = "PIKALOT_MCP_LOG_TEST_CHILD";
    if std::env::var(CHILD).is_ok_and(|value| value == name) {
        crate::service::init_logging(level).unwrap();
        action();
        return None;
    }
    let test = format!("service::mcp::logging::tests::{name}");
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env(CHILD, name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8(output.stderr).unwrap())
}

#[test]
fn p5_rmcp_all_levels_filter_events_spans_and_bridged_targets() {
    let Some(log) = capture(
        "p5_rmcp_all_levels_filter_events_spans_and_bridged_targets",
        Level::TRACE,
        || {
            macro_rules! emit {
                ($level:expr) => {
                    tracing::event!(target: "rmcp", $level, payload = PRIVATE, "root event");
                    tracing::event!(target: "rmcp::service", $level, payload = PRIVATE, "child event");
                    tracing::event!(target: "log", $level, log.target = "rmcp", payload = PRIVATE, "bridged root");
                    tracing::event!(target: "log", $level, log.target = "rmcp::service", payload = PRIVATE, "bridged child");
                    let root = tracing::span!(target: "rmcp", $level, "private root", payload = PRIVATE);
                    let child = tracing::span!(target: "rmcp::transport::streamable_http_server::tower", $level, "private child", payload = PRIVATE);
                    assert!(root.is_disabled());
                    assert!(child.is_disabled());
                    let _root = root.enter();
                    let _child = child.enter();
                    tracing::info!(target: "pikalot_server::service::mcp", "P5_LOG_INSIDE_CONTROL");
                };
            }
            emit!(Level::TRACE);
            emit!(Level::DEBUG);
            emit!(Level::INFO);
            emit!(Level::WARN);
            emit!(Level::ERROR);
            tracing::debug!(target: "pikalot_server::service::mcp", "P5_LOG_APPLICATION_DEBUG");
            tracing::debug!(target: "rmcp_extra", "P5_LOG_NEAR_PREFIX");
            tracing::event!(target: "log", Level::DEBUG, log.target = "other::service", "P5_LOG_BRIDGED_CONTROL");
            let allowed = tracing::info_span!(target: "pikalot_server::service::mcp", "application", field = "P5_LOG_ALLOWED_SPAN");
            assert!(!allowed.is_disabled());
            let _entered = allowed.enter();
            tracing::info!("P5_LOG_SPAN_CONTROL");
        },
    ) else {
        return;
    };
    assert!(!log.contains(PRIVATE), "{log}");
    assert!(log.contains("P5_LOG_APPLICATION_DEBUG"), "{log}");
    assert!(log.contains("P5_LOG_NEAR_PREFIX"), "{log}");
    assert!(log.contains("P5_LOG_BRIDGED_CONTROL"), "{log}");
    assert!(log.contains("P5_LOG_ALLOWED_SPAN"), "{log}");
    assert_eq!(log.matches("P5_LOG_INSIDE_CONTROL").count(), 5, "{log}");
}

#[test]
fn p5_rmcp_filter_preserves_warn_threshold() {
    let Some(log) = capture(
        "p5_rmcp_filter_preserves_warn_threshold",
        Level::WARN,
        || {
            tracing::trace!("P5_LOG_BELOW_TRACE");
            tracing::debug!("P5_LOG_BELOW_DEBUG");
            tracing::info!("P5_LOG_BELOW_INFO");
            tracing::event!(target: "log", Level::INFO, log.target = "other::service", "P5_LOG_BRIDGED_BELOW");
            tracing::warn!("P5_LOG_ALLOWED_WARN");
            tracing::error!("P5_LOG_ALLOWED_ERROR");
            tracing::warn!(target: "rmcp", payload = PRIVATE);
            tracing::event!(target: "log", Level::ERROR, log.target = "rmcp::service", payload = PRIVATE);
        },
    ) else {
        return;
    };
    assert!(!log.contains("P5_LOG_BELOW"), "{log}");
    assert!(!log.contains("P5_LOG_BRIDGED_BELOW"), "{log}");
    assert!(!log.contains(PRIVATE), "{log}");
    assert!(log.contains("P5_LOG_ALLOWED_WARN"), "{log}");
    assert!(log.contains("P5_LOG_ALLOWED_ERROR"), "{log}");
}

#[test]
fn p5_rmcp_filter_preserves_error_threshold() {
    let Some(log) = capture(
        "p5_rmcp_filter_preserves_error_threshold",
        Level::ERROR,
        || {
            tracing::warn!("P5_LOG_BELOW_WARN");
            tracing::error!("P5_LOG_ALLOWED_ERROR");
            tracing::error!(target: "rmcp::service", payload = PRIVATE);
            tracing::event!(target: "log", Level::ERROR, log.target = "rmcp", payload = PRIVATE);
        },
    ) else {
        return;
    };
    assert!(!log.contains("P5_LOG_BELOW_WARN"), "{log}");
    assert!(!log.contains(PRIVATE), "{log}");
    assert!(log.contains("P5_LOG_ALLOWED_ERROR"), "{log}");
}
