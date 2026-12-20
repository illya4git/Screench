//! Notification-area icon. The glyph (four corner brackets around a dot) is
//! drawn in code at the exact tray size, monochrome like the system icons:
//! white on a dark taskbar, near-black on a light one.

use std::ffi::c_void;

use anyhow::{Result, bail};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HBITMAP,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, HICON, ICONINFO, SM_CXSMICON, WM_APP,
};
use windows::core::w;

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
    let s = look.size;
    let (r, g, b) = if look.light_taskbar {
        (0x1C, 0x1C, 0x1C)
    } else {
        (0xFF, 0xFF, 0xFF)
    };
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: s,
                biHeight: -s,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let pixels = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (s * s) as usize);
        for (px, ink) in pixels.iter_mut().zip(crate::icon::glyph(s)) {
            *px = if ink { [b, g, r, 0xFF] } else { [0; 4] };
        }
        // With a 32-bit colour bitmap the alpha channel decides; the mask is unused.
        let mask_bits = vec![0u8; ((s + 15) / 16 * 2 * s) as usize];
        let mask: HBITMAP = CreateBitmap(s, s, 1, 1, Some(mask_bits.as_ptr() as *const c_void));
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        Ok(icon?)
    }
}
