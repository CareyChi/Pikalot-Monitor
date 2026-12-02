use tracing::{
    field::{Field, Visit},
    Event, Metadata, Subscriber,
};
use tracing_subscriber::layer::{Context, Layer};

pub(in crate::service) struct McpLogFilter;

impl<S: Subscriber> Layer<S> for McpLogFilter {
    fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, S>) -> bool {
        !is_rmcp_target(metadata.target())
    }

    fn event_enabled(&self, event: &Event<'_>, _: Context<'_, S>) -> bool {
        if event.metadata().target() != "log" {
            return true;
        }
        let mut target = LogTarget::default();
        event.record(&mut target);
        !target.excluded
    }
}

fn is_rmcp_target(target: &str) -> bool {
    target == "rmcp" || target.starts_with("rmcp::")
}

#[derive(Default)]
struct LogTarget {
    excluded: bool,
}

impl Visit for LogTarget {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "log.target" {
            self.excluded = is_rmcp_target(value);
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

#[cfg(test)]
mod tests;
