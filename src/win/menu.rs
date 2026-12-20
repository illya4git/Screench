//! Popup menus built from a small description, shown modally at a point.

use anyhow::Result;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENU_ITEM_FLAGS, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, WM_NULL,
};
use windows::core::HSTRING;

pub enum Item {
    /// Clickable entry; `id` must be non-zero.
    Command {
        id: u32,
        text: String,
    },
    /// Entry that does nothing when clicked, shown in normal text.
    Info(String),
    Disabled(String),
    Separator,
    Submenu(String, Vec<Item>),
}

/// `&` marks an accelerator in menu text; show it literally.
fn escape(text: &str) -> HSTRING {
    HSTRING::from(text.replace('&', "&&"))
}

unsafe fn build(items: &[Item]) -> Result<HMENU> {
    unsafe {
        let menu = CreatePopupMenu()?;
        for item in items {
            let (flags, id, text): (MENU_ITEM_FLAGS, usize, Option<HSTRING>) = match item {
                Item::Command { id, text } => (MF_STRING, *id as usize, Some(escape(text))),
                Item::Info(text) => (MF_STRING, 0, Some(escape(text))),
                Item::Disabled(text) => (MF_STRING | MF_GRAYED, 0, Some(escape(text))),
                Item::Separator => (MF_SEPARATOR, 0, None),
                Item::Submenu(text, children) => {
                    let sub = build(children)?;
                    (MF_POPUP, sub.0 as usize, Some(escape(text)))
                }
            };
            match &text {
                Some(t) => AppendMenuW(menu, flags, id, t)?,
                None => AppendMenuW(menu, flags, id, None)?,
            }
        }
        Ok(menu)
    }
}

/// Show the menu at screen point (x, y); returns the chosen command id.
pub fn track(owner: HWND, items: &[Item], x: i32, y: i32) -> Result<Option<u32>> {
    unsafe {
        let menu = build(items)?;
        // Without this the menu doesn't close when clicking elsewhere.
        let _ = SetForegroundWindow(owner);
        let chosen = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, owner, None);
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu); // also destroys submenus
        Ok((chosen.0 != 0).then_some(chosen.0 as u32))
    }
}
