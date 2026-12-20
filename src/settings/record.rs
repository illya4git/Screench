//! Hotkey recording from the settings window, done by a windowless helper
//! process (see `win::keyhook` for why it can't run in this process).

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

use anyhow::{Context, Result};

use crate::hotkey::Hotkey;
pub use crate::win::keyhook::Recorded;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// An active recording. Dropping it cancels the helper.
pub struct Recorder {
    child: Child,
    rx: Receiver<Recorded>,
}

/// The helper's one line of output.
fn parse_line(line: &str) -> Recorded {
    line.trim()
        .strip_prefix("key ")
        .and_then(|spec| spec.parse::<Hotkey>().ok())
        .map_or(Recorded::Cancelled, Recorded::Key)
}

impl Recorder {
    /// `notify` runs (on a reader thread) when the result arrives.
    pub fn start(notify: impl Fn() + Send + 'static) -> Result<Recorder> {
        let exe = std::env::current_exe().context("locating screench.exe")?;
        let mut child = Command::new(exe)
            .arg("--record-hotkey")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("starting the key recorder")?;
        let stdout = child.stdout.take().context("recorder has no output")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            // EOF without a line (helper killed) counts as cancel.
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(parse_line(&line));
            notify();
        });
        Ok(Recorder { child, rx })
    }

    pub fn try_result(&self) -> Option<Recorded> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_helper_output() {
        assert_eq!(
            parse_line("key Ctrl+Alt+F13\r\n"),
            Recorded::Key("Ctrl+Alt+F13".parse().unwrap())
        );
        assert_eq!(
            parse_line("key Ctrl+VK0xE2\n"),
            Recorded::Key("Ctrl+VK0xE2".parse().unwrap())
        );
        assert_eq!(parse_line("cancel\n"), Recorded::Cancelled);
        assert_eq!(parse_line(""), Recorded::Cancelled);
    }
}
