//! Sends shots to Telegram on a thread of its own, so a slow or failing
//! upload never delays saving or the clipboard.
//!
//! Shots go out in order. Connectivity problems, rate limits and server
//! errors are retried with backoff (about two minutes in all, enough for a
//! dropped Wi-Fi or waking from sleep); other errors drop the shot at
//! once. Pending uploads live in memory only and are dropped at exit.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use crate::config::TelegramTarget;
use crate::telegram::{Bot, Error};

/// Waits between attempts; one more attempt than there are waits.
const BACKOFF_SECS: [u64; 4] = [5, 15, 30, 60];

pub struct Job {
    pub png: Arc<Vec<u8>>,
    pub file_name: String,
    pub target: TelegramTarget,
}

enum Msg {
    Job(Job),
    Stop,
}

pub struct Uploader {
    tx: Sender<Msg>,
}

impl Uploader {
    pub fn spawn() -> Uploader {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("upload".into())
            .spawn(move || run(rx))
            .expect("spawning upload thread");
        Uploader { tx }
    }

    pub fn submit(&self, job: Job) {
        if self.tx.send(Msg::Job(job)).is_err() {
            tracing::error!("upload thread is gone; shot not sent to Telegram");
        }
    }
}

impl Drop for Uploader {
    /// Not joined: an upload in flight could hold up exit for a minute.
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

/// Delay before attempt number `attempt + 1`, or `None` to give up.
fn backoff(attempt: usize, error: &Error) -> Option<Duration> {
    if !error.is_retryable() {
        return None;
    }
    let wait = Duration::from_secs(*BACKOFF_SECS.get(attempt)?);
    Some(error.retry_after().map_or(wait, |asked| asked.max(wait)))
}

struct Queue {
    rx: Receiver<Msg>,
    jobs: VecDeque<(Job, usize)>,
}

impl Queue {
    /// Wait up to `timeout` (forever if `None`), queueing jobs that arrive.
    /// Returns false once asked to stop.
    fn collect(&mut self, timeout: Option<Duration>) -> bool {
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            let msg = match deadline {
                None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(d) => self
                    .rx
                    .recv_timeout(d.saturating_duration_since(Instant::now())),
            };
            match msg {
                Ok(Msg::Job(job)) => {
                    self.jobs.push_back((job, 0));
                    if deadline.is_none() {
                        return true; // had nothing to do; now we have
                    }
                }
                Err(RecvTimeoutError::Timeout) => return true,
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn drain(&mut self) -> bool {
        self.collect(Some(Duration::ZERO))
    }
}

fn run(rx: Receiver<Msg>) {
    let mut queue = Queue {
        rx,
        jobs: VecDeque::new(),
    };
    // Reused while the token stays the same, keeping the connection warm.
    let mut bot: Option<(String, Bot)> = None;
    loop {
        let keep_going = if queue.jobs.is_empty() {
            queue.collect(None)
        } else {
            queue.drain()
        };
        if !keep_going {
            break;
        }
        let Some((job, attempt)) = queue.jobs.pop_front() else {
            continue;
        };
        if bot.as_ref().is_none_or(|(t, _)| *t != job.target.token) {
            bot = Some((job.target.token.clone(), Bot::new(&job.target.token)));
        }
        let client = &bot.as_ref().expect("set above").1;
        match client.send_document(job.target.chat_id, &job.file_name, &job.png) {
            Ok(()) => tracing::info!("sent {} to Telegram", job.file_name),
            Err(e) => match backoff(attempt, &e) {
                Some(wait) => {
                    tracing::warn!(
                        "sending {} to Telegram failed, retrying in {} s: {e}",
                        job.file_name,
                        wait.as_secs()
                    );
                    queue.jobs.push_front((job, attempt + 1));
                    if !queue.collect(Some(wait)) {
                        break;
                    }
                }
                None => tracing::error!("{} not sent to Telegram: {e}", job.file_name),
            },
        }
    }
    if !queue.jobs.is_empty() {
        tracing::warn!(
            "{} shot(s) not sent to Telegram: Screench is exiting",
            queue.jobs.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(code: u16, retry_after: Option<u64>) -> Error {
        Error::Api {
            code,
            description: String::new(),
            retry_after,
        }
    }

    #[test]
    fn retries_follow_the_schedule_then_stop() {
        let net = Error::Network("down".into());
        let waits: Vec<_> = (0..6).map(|a| backoff(a, &net)).collect();
        assert_eq!(
            waits,
            [5, 15, 30, 60]
                .map(|s| Some(Duration::from_secs(s)))
                .into_iter()
                .chain([None, None])
                .collect::<Vec<_>>()
        );
        let total: u64 = BACKOFF_SECS.iter().sum();
        assert!(
            (90..=150).contains(&total),
            "about two minutes, got {total} s"
        );
    }

    #[test]
    fn rate_limit_wait_is_respected() {
        assert_eq!(
            backoff(0, &api(429, Some(40))),
            Some(Duration::from_secs(40))
        );
        assert_eq!(
            backoff(3, &api(429, Some(1))),
            Some(Duration::from_secs(60))
        );
    }

    #[test]
    fn permanent_errors_are_not_retried() {
        assert_eq!(backoff(0, &api(401, None)), None);
        assert_eq!(backoff(0, &api(403, None)), None);
    }

    #[test]
    fn stop_interrupts_a_wait() {
        let (tx, rx) = channel();
        let mut q = Queue {
            rx,
            jobs: VecDeque::new(),
        };
        tx.send(Msg::Stop).unwrap();
        let started = Instant::now();
        assert!(!q.collect(Some(Duration::from_secs(60))));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
