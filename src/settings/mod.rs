//! `screench.exe --settings`: a separate, short-lived process with the
//! settings window. It edits config.toml; the resident process notices the
//! change and applies it, so the two never need to talk directly.

mod record;
mod store;
mod telegram;
mod tray_icon;
mod ui;

use std::sync::Arc;

use anyhow::{Result, anyhow};
use eframe::egui;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, w};

use crate::paths::Paths;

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
        if let Ok(hwnd) = FindWindowW(None, &HSTRING::from(WINDOW_TITLE)) {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        true
    }
}

/// The app icon at 64 px, from the same .ico that is embedded in the exe.
fn window_icon() -> egui::IconData {
    const ICO: &[u8] = include_bytes!("../../assets/screench.ico");
    match ico_png_rgba(ICO, 64) {
        Some((rgba, width, height)) => egui::IconData {
            rgba,
            width,
            height,
        },
        None => egui::IconData::default(),
    }
}

/// Decode the PNG-compressed entry of size `want` from an .ico file.
fn ico_png_rgba(ico: &[u8], want: u32) -> Option<(Vec<u8>, u32, u32)> {
    let count = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let entry = (0..count)
        .map(|i| ico.get(6 + i * 16..22 + i * 16))
        .find(|e| e.is_some_and(|e| (if e[0] == 0 { 256 } else { e[0] as u32 }) == want))??;
    let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
    let data = ico.get(offset..offset + len)?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    (info.color_type == png::ColorType::Rgba).then(|| {
        buf.truncate(info.buffer_size());
        (buf, info.width, info.height)
    })
}

pub fn run(paths: Paths) -> Result<()> {
    if focus_existing() {
        tracing::debug!("settings already open; focused it");
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size([480.0, 640.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(Arc::new(window_icon())),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(ui::SettingsApp::new(cc, paths)))),
    )
    .map_err(|e| anyhow!("settings window: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_decodes_from_embedded_ico() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (64, 64));
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert!(icon.rgba.chunks(4).any(|p| p[3] == 255), "icon is blank");
    }
}
