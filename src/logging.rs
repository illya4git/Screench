//! Log file (plus stderr in debug builds) and the recent-errors list.
//!
//! Every process role writes to the same screench.log; lines from the
//! settings window and the recorder helper are tagged with their role.
//! Each event is a single append, so processes don't interleave mid-line.

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{ChronoLocal, FormatTime};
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

/// Which process is logging.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Resident,
    Settings,
    Recorder,
}

impl Role {
    fn tag(self) -> Option<&'static str> {
        match self {
            Role::Resident => None,
            Role::Settings => Some("settings"),
            Role::Recorder => Some("recorder"),
        }
    }
}

/// Timestamp, then the role tag for processes other than the resident one.
struct Timer {
    clock: ChronoLocal,
    tag: Option<&'static str>,
}

impl FormatTime for Timer {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        self.clock.format_time(w)?;
        match self.tag {
            Some(tag) => write!(w, " [{tag}]"),
            None => Ok(()),
        }
    }
}

/// Panics become log entries: release builds have no console to show them.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default(info);
    }));
}

/// Keep the returned guard alive: dropping it flushes and stops logging.
pub fn init(paths: &Paths, role: Role) -> WorkerGuard {
    // Only the resident process rotates, so others never rename a log in use.
    if role == Role::Resident {
        rotate(paths);
    }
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
        .with_timer(Timer {
            clock: ChronoLocal::new("%Y-%m-%d %H:%M:%S%.3f".into()),
            tag: role.tag(),
        })
        .with_writer(writer)
        .with_filter(level);
    tracing_subscriber::registry()
        .with(fmt)
        .with(errors::RecentErrorsLayer)
        .init();
    log_panics();
    guard
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(role: Role) -> String {
        let mut out = String::new();
        let timer = Timer {
            clock: ChronoLocal::new("T".into()),
            tag: role.tag(),
        };
        timer.format_time(&mut Writer::new(&mut out)).unwrap();
        out
    }

    #[test]
    fn non_resident_lines_are_tagged() {
        assert_eq!(stamp(Role::Resident), "T");
        assert_eq!(stamp(Role::Settings), "T [settings]");
        assert_eq!(stamp(Role::Recorder), "T [recorder]");
    }
}
