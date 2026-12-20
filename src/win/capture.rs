//! Silent screen capture with GDI `BitBlt` from the desktop DC.
//! No border, no sound, works across monitors in one call.
//! Requires per-monitor-v2 DPI awareness so coordinates are physical pixels.

use std::ffi::c_void;

use anyhow::{Result, bail};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use crate::geom::{Point, Rect};

/// Captured pixels: top-down rows, 4 bytes per pixel in B, G, R, A order, alpha = 255.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub fn cursor_pos() -> Result<Point> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p)? };
    Ok(Point { x: p.x, y: p.y })
}

/// Bounding box of all monitors.
pub fn virtual_screen() -> Rect {
    unsafe {
        Rect {
            left: GetSystemMetrics(SM_XVIRTUALSCREEN),
            top: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Releases GDI resources in reverse order of acquisition.
struct Gdi {
    screen: HDC,
    mem: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                SelectObject(self.mem, self.previous);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            if !self.mem.is_invalid() {
                let _ = DeleteDC(self.mem);
            }
            if !self.screen.is_invalid() {
                ReleaseDC(None, self.screen);
            }
        }
    }
}

pub fn capture(rect: Rect) -> Result<Image> {
    let (w, h) = (rect.width, rect.height);
    if w <= 0 || h <= 0 {
        bail!("empty capture region {rect:?}");
    }
    unsafe {
        let mut gdi = Gdi {
            screen: GetDC(None),
            mem: HDC::default(),
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
        };
        if gdi.screen.is_invalid() {
            bail!("GetDC(desktop) failed");
        }
        gdi.mem = CreateCompatibleDC(Some(gdi.screen));
        if gdi.mem.is_invalid() {
            bail!("CreateCompatibleDC failed");
        }

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // negative: top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        gdi.bitmap = CreateDIBSection(Some(gdi.mem), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        if bits.is_null() {
            bail!("CreateDIBSection returned no pixel buffer");
        }
        gdi.previous = SelectObject(gdi.mem, gdi.bitmap.into());

        BitBlt(
            gdi.mem,
            0,
            0,
            w,
            h,
            Some(gdi.screen),
            rect.left,
            rect.top,
            SRCCOPY,
        )?;
        let _ = GdiFlush();

        let len = w as usize * h as usize * 4;
        let mut bgra = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        // The desktop DC leaves alpha undefined; screenshots are opaque.
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(Image {
            width: w as u32,
            height: h as u32,
            bgra,
        })
    }
}
