//! Log file (plus stderr in debug builds) and the recent-errors list.

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::time::ChronoLocal;
use tracing_subscriber::fmt::writer::{BoxMakeWriter, MakeWriterExt};
use tracing_subscriber::prelude::*;

use crate::errors;
use crate::paths::{LOG_FILE_NAME, Paths};

const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// Keep the log bounded: past the limit, the current log becomes the old one.
fn rotate(paths: &Paths) {
    if std::fs::metadata(&paths.log).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
        let _ = std::fs::rename(&paths.log, &paths.old_log);
    }
}

/// Keep the returned guard alive: dropping it flushes and stops logging.
pub fn init(paths: &Paths) -> WorkerGuard {
    rotate(paths);
    let (file, guard) =
        tracing_appender::non_blocking(tracing_appender::rolling::never(&paths.dir, LOG_FILE_NAME));
    let (writer, level) = if cfg!(debug_assertions) {
        (
            BoxMakeWriter::new(file.and(std::io::stderr)),
            LevelFilter::DEBUG,
        )
    } else {
        (BoxMakeWriter::new(file), LevelFilter::INFO)
    };
    let fmt = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_target(false)
        .with_timer(ChronoLocal::new("%Y-%m-%d %H:%M:%S%.3f".into()))
        .with_writer(writer)
        .with_filter(level);
    tracing_subscriber::registry()
        .with(fmt)
        .with(errors::RecentErrorsLayer)
        .init();
    guard
}
