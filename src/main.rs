// Release builds have no console window; debug builds keep one for log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod geom;
mod hotkey;
mod output;
mod state;
mod win;

use std::process::ExitCode;

use anyhow::{Context, Result};
use tracing_subscriber::fmt::time::ChronoLocal;
use tracing_subscriber::fmt::writer::MakeWriterExt;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::w;

fn init_logging(dir: &std::path::Path) -> tracing_appender::non_blocking::WorkerGuard {
    let (file, guard) =
        tracing_appender::non_blocking(tracing_appender::rolling::never(dir, "screench.log"));
    let builder = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .with_timer(ChronoLocal::new("%Y-%m-%d %H:%M:%S%.3f".into()));
    if cfg!(debug_assertions) {
        builder
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(file.and(std::io::stderr))
            .init();
    } else {
        builder
            .with_max_level(tracing::Level::INFO)
            .with_writer(file)
            .init();
    }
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
        Some("--quit") => {
            if !app::post_quit_to_running()? {
                eprintln!("Screench is not running");
            }
            return Ok(ExitCode::SUCCESS);
        }
        Some(other) => {
            eprintln!("unknown argument `{other}`; usage: screench [--quit]");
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
    let config = config::load(&dir.join("config.toml")).unwrap_or_else(|e| {
        tracing::error!("config error, using defaults: {e:#}");
        config::Config::default()
    });
    app::run(config)?;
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
