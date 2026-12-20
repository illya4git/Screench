//! `screench.exe --settings`: a separate, short-lived process with the
//! settings window. It edits config.toml; the resident process notices the
//! change and applies it, so the two never need to talk directly.

mod record;
mod store;
mod ui;

use std::sync::Arc;

use anyhow::{Result, anyhow};
use eframe::egui;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::w;

use crate::config;

pub const WINDOW_TITLE: &str = "Screench Settings";
/// A recording nobody finishes ends by itself, so a stray helper can't
/// keep swallowing keys.
pub const RECORD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// If a settings window is already open, bring it forward instead.
fn focus_existing() -> bool {
    unsafe {
        let _ = CreateMutexW(None, false, w!("Local\\Screench.Settings"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false; // we are the only one; the mutex lives until exit
        }
        if let Ok(hwnd) = FindWindowW(None, w!("Screench Settings")) {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        true
    }
}

pub fn run() -> Result<()> {
    if focus_existing() {
        return Ok(());
    }
    let dir = config::app_dir()?;
    std::fs::create_dir_all(&dir)?;
    let config_path = dir.join("config.toml");
    let log_path = dir.join(crate::LOG_FILE);

    const ICON: u32 = 64;
    let icon = egui::IconData {
        rgba: crate::icon::app_icon_rgba(ICON),
        width: ICON,
        height: ICON,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size([480.0, 372.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(Arc::new(icon)),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(ui::SettingsApp::new(cc, config_path, log_path)))),
    )
    .map_err(|e| anyhow!("settings window: {e}"))
}
