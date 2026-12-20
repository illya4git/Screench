// Release builds have no console window; debug builds keep one for log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod errors;
mod geom;
mod hotkey;
mod icon;
mod output;
mod settings;
mod state;
mod win;

use std::process::ExitCode;

use anyhow::{Context, Result};
use std::path::Path;

use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::time::ChronoLocal;
use tracing_subscriber::fmt::writer::{BoxMakeWriter, MakeWriterExt};
use tracing_subscriber::prelude::*;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::w;

const LOG_FILE: &str = "screench.log";
const OLD_LOG_FILE: &str = "screench.old.log";
const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// Keep the log bounded: past the limit, the current log becomes the old one.
fn rotate_log(dir: &Path) {
    let log = dir.join(LOG_FILE);
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
        let _ = std::fs::rename(&log, dir.join(OLD_LOG_FILE));
    }
}

fn init_logging(dir: &Path) -> tracing_appender::non_blocking::WorkerGuard {
    rotate_log(dir);
    let (file, guard) =
        tracing_appender::non_blocking(tracing_appender::rolling::never(dir, LOG_FILE));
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

/// Held for the process lifetime; a second instance sees ERROR_ALREADY_EXISTS.
fn acquire_single_instance() -> Result<Option<HANDLE>> {
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\Screench.SingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(None);
        }
        Ok(Some(handle))
    }
}

fn run() -> Result<ExitCode> {
    match std::env::args().nth(1).as_deref() {
        None => {}
        Some("--record-hotkey") => {
            // Helper for the settings window: prints `key <spec>` or `cancel`.
            let recorder = win::keyhook::Recorder::start(|| {})?;
            let line = match recorder.wait(settings::RECORD_TIMEOUT) {
                Some(win::keyhook::Recorded::Key(hk)) => format!("key {hk}"),
                _ => "cancel".to_string(),
            };
            println!("{line}");
            return Ok(ExitCode::SUCCESS);
        }
        Some("--settings") => {
            settings::run()?;
            return Ok(ExitCode::SUCCESS);
        }
        Some("--quit") => {
            if !app::post_quit_to_running()? {
                eprintln!("Screench is not running");
            }
            return Ok(ExitCode::SUCCESS);
        }
        Some(other) => {
            eprintln!("unknown argument `{other}`; usage: screench [--settings | --quit]");
            return Ok(ExitCode::from(2));
        }
    }

    // Must precede any window or coordinate call: physical pixels everywhere.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let dir = config::app_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let _log_guard = init_logging(&dir);

    let Some(_instance) = acquire_single_instance()? else {
        tracing::info!("another instance is already running; exiting");
        return Ok(ExitCode::SUCCESS);
    };

    tracing::info!("Screench {} starting", env!("CARGO_PKG_VERSION"));
    app::run(&dir, dir.join(LOG_FILE))?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            tracing::error!("fatal: {e:#}");
            eprintln!("fatal: {e:#}");
            ExitCode::FAILURE
        }
    }
}
