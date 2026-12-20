//! Put a screenshot on the clipboard in two formats:
//! - "PNG" (registered format): lossless, read by browsers, Office, Slack, etc.
//! - CF_DIB: the classic bitmap format every Windows app understands.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;
use windows::core::w;

use super::capture::Image;

struct OpenClipboardGuard;

impl Drop for OpenClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Another app may hold the clipboard briefly; retry for up to ~0.5 s.
fn open() -> Result<OpenClipboardGuard> {
    let mut last = None;
    for _ in 0..25 {
        match unsafe { OpenClipboard(None) } {
            Ok(()) => return Ok(OpenClipboardGuard),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(last.unwrap()).context("clipboard is held by another application")
}

/// Copy `data` into a movable global block, as the clipboard requires.
fn global_copy(data: &[&[u8]]) -> Result<HGLOBAL> {
    let len: usize = data.iter().map(|d| d.len()).sum();
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, len)?;
        let ptr = GlobalLock(mem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(mem));
            bail!("GlobalLock failed");
        }
        let mut off = 0;
        for d in data {
            std::ptr::copy_nonoverlapping(d.as_ptr(), ptr.add(off), d.len());
            off += d.len();
        }
        let _ = GlobalUnlock(mem);
        Ok(mem)
    }
}

/// Hand a global block to the clipboard; it owns the block on success only.
fn set(format: u32, mem: HGLOBAL) -> Result<()> {
    unsafe {
        if let Err(e) = SetClipboardData(format, Some(HANDLE(mem.0))) {
            let _ = GlobalFree(Some(mem));
            return Err(e.into());
        }
    }
    Ok(())
}

fn dib(image: &Image) -> (BITMAPINFOHEADER, Vec<u8>) {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: image.width as i32,
        biHeight: image.height as i32, // positive: bottom-up, the most compatible layout
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: image.bgra.len() as u32,
        ..Default::default()
    };
    let stride = image.width as usize * 4;
    let mut pixels = Vec::with_capacity(image.bgra.len());
    for row in image.bgra.chunks_exact(stride).rev() {
        pixels.extend_from_slice(row);
    }
    (header, pixels)
}

pub fn set_image(image: &Image, png: &[u8]) -> Result<()> {
    let (header, pixels) = dib(image);
    let header_bytes = unsafe {
        std::slice::from_raw_parts(
            &header as *const BITMAPINFOHEADER as *const u8,
            size_of::<BITMAPINFOHEADER>(),
        )
    };
    let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if png_format == 0 {
        bail!("RegisterClipboardFormat(PNG) failed");
    }

    let _guard = open()?;
    unsafe { EmptyClipboard()? };
    set(png_format, global_copy(&[png])?).context("setting PNG clipboard data")?;
    set(CF_DIB.0 as u32, global_copy(&[header_bytes, &pixels])?)
        .context("setting DIB clipboard data")?;
    Ok(())
}
