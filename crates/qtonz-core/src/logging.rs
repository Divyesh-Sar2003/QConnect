//! Tracing setup: daily-rotated file in the logs directory plus stderr.

use std::path::Path;
use std::sync::OnceLock;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

static GUARD: OnceLock<WorkerGuard> = OnceLock::new();

/// Initialise logging once. `level` is a tracing filter directive (`info`,
/// `qtonz_net=debug,info`); `RUST_LOG` overrides it when set. Safe to call twice
/// (the second call is a no-op).
pub fn init(logs_dir: &Path, level: &str, also_stderr: bool) {
    if GUARD.get().is_some() {
        return;
    }
    let _ = std::fs::create_dir_all(logs_dir);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    let file_appender = tracing_appender::rolling::daily(logs_dir, "qtonz.log");
    let (file_writer, guard) = tracing_appender::non_blocking(file_appender);

    let file_layer = fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_writer(file_writer);
    let registry = tracing_subscriber::registry().with(filter).with(file_layer);
    if also_stderr {
        let _ = registry
            .with(fmt::layer().with_writer(std::io::stderr).with_target(false))
            .try_init();
    } else {
        let _ = registry.try_init();
    }
    let _ = GUARD.set(guard);
}
