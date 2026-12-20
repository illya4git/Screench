//! In-memory list of the most recent errors, shown in the tray menu.
//! Filled by a tracing layer, so every `tracing::error!` lands here as well
//! as in the log file.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Mutex;

use chrono::{DateTime, Local};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

const CAPACITY: usize = 10;

#[derive(Debug, Clone)]
pub struct Entry {
    pub time: DateTime<Local>,
    pub message: String,
}

static RECENT: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

fn with_recent<R>(f: impl FnOnce(&mut VecDeque<Entry>) -> R) -> R {
    // A panic while holding the lock can't leave the queue inconsistent.
    let mut guard = RECENT.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)
}

fn push(entry: Entry) {
    with_recent(|q| {
        if q.len() == CAPACITY {
            q.pop_front();
        }
        q.push_back(entry);
    });
}

/// Newest first.
pub fn recent() -> Vec<Entry> {
    with_recent(|q| q.iter().rev().cloned().collect())
}

pub fn clear() {
    with_recent(|q| q.clear());
}

#[derive(Default)]
struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }
}

pub struct RecentErrorsLayer;

impl<S: Subscriber> Layer<S> for RecentErrorsLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        if *event.metadata().level() == Level::ERROR {
            let mut v = MessageVisitor::default();
            event.record(&mut v);
            push(Entry {
                time: Local::now(),
                message: v.0,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn keeps_latest_errors_newest_first() {
        let subscriber = tracing_subscriber::registry().with(RecentErrorsLayer);
        tracing::subscriber::with_default(subscriber, || {
            clear();
            tracing::info!("not an error");
            for i in 0..CAPACITY + 3 {
                tracing::error!("failure {i}");
            }
            let r = recent();
            assert_eq!(r.len(), CAPACITY);
            assert_eq!(r[0].message, format!("failure {}", CAPACITY + 2));
            assert_eq!(r[CAPACITY - 1].message, "failure 3");
            clear();
            assert!(recent().is_empty());
        });
    }
}
