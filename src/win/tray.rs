//! Notification-area icon. Monochrome like the system icons: white on a
//! dark taskbar, near-black on a light one, loaded at the exact tray size
//! from the icons embedded in the exe (see assets/ and build.rs).

use std::ffi::c_void;

use anyhow::{Result, bail};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXSMICON, WM_APP,
};
use windows::core::{PCWSTR, w};

use crate::resources;

/// Callback message the shell sends for icon clicks.
pub const WM_APP_TRAY: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
const TOOLTIP: &str = "Screench";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    size: i32,
    light_taskbar: bool,
}

impl Look {
    fn current() -> Look {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        Look {
            size: size.max(16),
            light_taskbar: system_uses_light_theme(),
        }
    }
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    look: Look,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Result<Tray> {
        let look = Look::current();
        let mut tray = Tray {
            hwnd,
            icon: create_icon(look)?,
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

    /// Redraw the icon if the taskbar theme or icon size changed.
    pub fn refresh(&mut self) -> Result<()> {
        let look = Look::current();
        if look == self.look {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.icon, create_icon(look)?);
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

fn create_icon(look: Look) -> Result<HICON> {
    let id = if look.light_taskbar {
        resources::ICON_TRAY_LIGHT
    } else {
        resources::ICON_TRAY_DARK
    };
    unsafe {
        let module = GetModuleHandleW(None)?;
        // MAKEINTRESOURCE: a numeric id passed in place of a name.
        let name = PCWSTR(id as usize as *const u16);
        // Picks the closest size in the .ico; the assets cover 100–300% scaling.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icons_load_from_embedded_resources() {
        for light_taskbar in [false, true] {
            for size in [16, 20, 24, 32, 48] {
                let icon = create_icon(Look {
                    size,
                    light_taskbar,
                })
                .unwrap_or_else(|e| panic!("size {size}, light {light_taskbar}: {e}"));
                unsafe {
                    let _ = DestroyIcon(icon);
                }
            }
        }
    }
}
