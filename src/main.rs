// Release builds have no console window; debug builds keep one for log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod errors;
mod geom;
mod hotkey;
mod logging;
mod output;
mod paths;
mod resources;
mod settings;
mod state;
mod telegram;
mod upload;
mod win;

use std::process::ExitCode;

use anyhow::Result;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::w;

use crate::paths::Paths;

const USAGE: &str = "usage: screench [--settings | --quit]";

/// What this process is for; picked by the first argument.
enum Mode {
    /// No argument: the resident process with hotkeys and the tray icon.
    Resident,
    /// `--settings`: the settings window.
    Settings,
    /// `--quit`: ask the running instance to exit.
    Quit,
    /// `--record-hotkey`: internal helper for the settings window.
    RecordHotkey,
}

impl Mode {
    fn from_args() -> Result<Mode, String> {
        match std::env::args().nth(1).as_deref() {
            None => Ok(Mode::Resident),
            Some("--settings") => Ok(Mode::Settings),
            Some("--quit") => Ok(Mode::Quit),
            Some("--record-hotkey") => Ok(Mode::RecordHotkey),
            Some(other) => Err(format!("unknown argument `{other}`; {USAGE}")),
        }
    }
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

fn run_resident() -> Result<()> {
    // Must precede any window or coordinate call: physical pixels everywhere.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let paths = Paths::locate()?;
    let _log_guard = logging::init(&paths, logging::Role::Resident);
    let Some(_instance) = acquire_single_instance()? else {
        tracing::info!("another instance is already running; exiting");
        return Ok(());
    };
    tracing::info!("Screench {} starting", env!("CARGO_PKG_VERSION"));
    app::run(paths)
}

fn run_settings() -> Result<()> {
    let paths = Paths::locate()?;
    let _log_guard = logging::init(&paths, logging::Role::Settings);
    settings::run(paths).inspect_err(|e| tracing::error!("settings window failed: {e:#}"))
}

/// Prints `key <spec>` or `cancel` for the settings window to read.
fn run_record_hotkey() -> Result<()> {
    let _log_guard = Paths::locate().map(|p| logging::init(&p, logging::Role::Recorder));
    let recorder = win::keyhook::Recorder::start(|| {})?;
    let line = match recorder.wait(settings::RECORD_TIMEOUT) {
        Some(win::keyhook::Recorded::Key(hk)) => format!("key {hk}"),
        _ => "cancel".to_string(),
    };
    println!("{line}");
    Ok(())
}

fn main() -> ExitCode {
    let mode = match Mode::from_args() {
        Ok(m) => m,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let result = match mode {
        Mode::Resident => run_resident(),
        Mode::Settings => run_settings(),
        Mode::RecordHotkey => run_record_hotkey(),
        Mode::Quit => app::post_quit_to_running().map(|running| {
            if !running {
                eprintln!("Screench is not running");
            }
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("fatal: {e:#}");
            eprintln!("fatal: {e:#}");
            ExitCode::FAILURE
        }
    }
}
