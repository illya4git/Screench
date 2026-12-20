//! Notification-area icon. Presets are monochrome like the system icons
//! (white on a dark taskbar, near-black on a light one) and embedded in
//! the exe (see assets/ and build.rs); a custom .ico is shown as is.
//! Windows picks the .ico image closest to the tray size.

use std::ffi::c_void;
use std::path::Path;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, LoadImageW, SM_CXSMICON,
    WM_APP,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::config::TrayIcon;
use crate::resources::{self, TrayPreset};

/// Callback message the shell sends for icon clicks.
pub const WM_APP_TRAY: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
const TOOLTIP: &str = "Screench";

/// Everything the icon's pixels depend on; reloaded when it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Look {
    size: i32,
    light_taskbar: bool,
    icon: TrayIcon,
}

impl Look {
    fn current(icon: TrayIcon) -> Look {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        Look {
            size: size.max(16),
            light_taskbar: system_uses_light_theme(),
            icon,
        }
    }
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    look: Look,
}

impl Tray {
    pub fn new(hwnd: HWND, choice: TrayIcon) -> Result<Tray> {
        let look = Look::current(choice);
        let mut tray = Tray {
            hwnd,
            icon: load(&look)?,
            look,
        };
        tray.add()?;
        Ok(tray)
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        for (dst, src) in d.szTip.iter_mut().zip(TOOLTIP.encode_utf16()) {
            *dst = src;
        }
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        d
    }

    /// Add the icon. Also used after Explorer restarts and forgets it.
    pub fn add(&mut self) -> Result<()> {
        let d = self.data();
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
                bail!("adding the tray icon failed");
            }
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
        Ok(())
    }

    /// Show a different icon.
    pub fn set_icon(&mut self, choice: TrayIcon) -> Result<()> {
        self.update(Look::current(choice))
    }

    /// Reload the icon if the taskbar theme or icon size changed.
    pub fn refresh(&mut self) -> Result<()> {
        self.update(Look::current(self.look.icon.clone()))
    }

    fn update(&mut self, look: Look) -> Result<()> {
        if look == self.look {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.icon, load(&look)?);
        self.look = look;
        let d = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
            let _ = DestroyIcon(old);
        }
        Ok(())
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let d = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// The taskbar follows the "system" theme, not the "apps" theme.
fn system_uses_light_theme() -> bool {
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r == ERROR_SUCCESS && value != 0
}

/// The chosen icon. A custom file that won't load falls back to the
/// default preset (and logs why), so the tray never shows a blank slot.
fn load(look: &Look) -> Result<HICON> {
    match &look.icon {
        TrayIcon::Preset(preset) => load_preset(preset, look),
        TrayIcon::File(path) => load_file(path, look.size).or_else(|e| {
            tracing::error!(
                "custom tray icon {} can't be used, showing the default: {e:#}",
                path.display()
            );
            load_preset(&resources::TRAY_PRESETS[0], look)
        }),
    }
}

fn load_preset(preset: &TrayPreset, look: &Look) -> Result<HICON> {
    let (id, _) = if look.light_taskbar {
        preset.light_taskbar
    } else {
        preset.dark_taskbar
    };
    unsafe {
        let module = GetModuleHandleW(None)?;
        // MAKEINTRESOURCE: a numeric id passed in place of a name.
        let name = PCWSTR(id as usize as *const u16);
        // Picks the closest size in the .ico; presets cover 100–300% scaling.
        let handle = LoadImageW(
            Some(module.into()),
            name,
            IMAGE_ICON,
            look.size,
            look.size,
            LR_DEFAULTCOLOR,
        )?;
        Ok(HICON(handle.0))
    }
}

/// A custom .ico file.
fn load_file(path: &Path, size: i32) -> Result<HICON> {
    unsafe {
        let handle = LoadImageW(
            None,
            &HSTRING::from(path.as_os_str()),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        )
        .with_context(|| format!("loading {}", path.display()))?;
        Ok(HICON(handle.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(icon: TrayIcon, size: i32, light_taskbar: bool) -> Look {
        Look {
            size,
            light_taskbar,
            icon,
        }
    }

    fn destroy(icon: HICON) {
        unsafe {
            let _ = DestroyIcon(icon);
        }
    }

    #[test]
    fn presets_load_from_embedded_resources() {
        for preset in resources::TRAY_PRESETS {
            for light in [false, true] {
                for size in [16, 20, 24, 32, 48] {
                    let icon = load_preset(preset, &look(TrayIcon::Preset(preset), size, light))
                        .unwrap_or_else(|e| panic!("{} {size} light={light}: {e}", preset.name));
                    destroy(icon);
                }
            }
        }
    }

    fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("screench-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn custom_ico_loads() {
        let path = temp_file(
            "icon.ico",
            include_bytes!("../../assets/tray/brackets-dark.ico"),
        );
        destroy(load_file(&path, 24).unwrap());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn broken_custom_icon_falls_back_to_default() {
        let bad = temp_file("broken.ico", b"definitely not an icon");
        assert!(load_file(&bad, 24).is_err());
        destroy(load(&look(TrayIcon::File(bad.clone()), 24, false)).unwrap());
        let missing = std::env::temp_dir().join("screench-no-such-icon.ico");
        destroy(load(&look(TrayIcon::File(missing), 24, false)).unwrap());
        let _ = std::fs::remove_file(bad);
    }
}
