//! The hidden window and its event queue.
//!
//! The window procedure only translates messages into `Event`s; the main
//! loop handles them. Modal loops (an open tray menu) dispatch straight to
//! the window procedure, so this keeps all real work in one place and free
//! of re-entrancy.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Result, bail};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, EndMenu, FindWindowW, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_HOTKEY,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::hotkeys::action_for_id;
use crate::config::Action;
use crate::win::tray::WM_APP_TRAY;

const WINDOW_CLASS: PCWSTR = w!("Screench.HiddenWindow");
/// Posted by `screench.exe --quit` to the running instance.
const WM_APP_QUIT: u32 = WM_APP + 1;
/// Timer that fires once config.toml has stopped changing.
pub const RELOAD_TIMER: usize = 1;
/// `NIN_SELECT | NINF_KEY`: icon activated with the keyboard (macro in the SDK).
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;

#[derive(Debug)]
pub enum Event {
    Hotkey(Action),
    TrayMenu { x: i32, y: i32 },
    TrayRefresh,
    TrayRecreate,
    ReloadConfig,
    Quit,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
}

/// Broadcast by Explorer when the taskbar is (re)created; icons must be re-added.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn push(event: Event) {
    EVENTS.with(|q| q.borrow_mut().push_back(event));
}

pub fn pop() -> Option<Event> {
    EVENTS.with(|q| q.borrow_mut().pop_front())
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn signed_words(v: usize) -> (i32, i32) {
    (
        (v & 0xFFFF) as u16 as i16 as i32,
        ((v >> 16) & 0xFFFF) as u16 as i16 as i32,
    )
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    match msg {
        WM_HOTKEY => {
            if let Some(action) = action_for_id(wparam.0) {
                push(Event::Hotkey(action));
            }
        }
        WM_APP_TRAY => {
            // NOTIFYICON_VERSION_4: event in LOWORD(lParam), anchor point in wParam.
            match loword(lparam.0 as usize) {
                // Any click, or keyboard activation, opens the menu.
                NIN_SELECT | NIN_KEYSELECT | WM_CONTEXTMENU => {
                    let (x, y) = signed_words(wparam.0);
                    push(Event::TrayMenu { x, y });
                }
                _ => {}
            }
        }
        WM_TIMER if wparam.0 == RELOAD_TIMER => push(Event::ReloadConfig),
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            push(Event::TrayRefresh);
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        // Sent by `taskkill` without /F and at sign-out: exit cleanly.
        WM_APP_QUIT | WM_CLOSE => {
            push(Event::Quit);
            // An open tray menu runs its own loop; end it so we quit now.
            unsafe {
                let _ = EndMenu();
            }
        }
        m if m != 0 && m == taskbar_created => push(Event::TrayRecreate),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

/// A never-shown top-level window. Not message-only: those miss the
/// broadcasts (theme change, taskbar re-creation) the tray depends on.
pub fn create_hidden_window() -> Result<HWND> {
    unsafe {
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            bail!(
                "RegisterClass failed: {}",
                windows::core::Error::from_thread()
            );
        }
        Ok(CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WINDOW_CLASS,
            w!("Screench"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?)
    }
}

/// Ask a running instance to exit. Returns false if none is running.
pub fn post_quit_to_running() -> Result<bool> {
    unsafe {
        let Ok(hwnd) = FindWindowW(WINDOW_CLASS, None) else {
            return Ok(false);
        };
        PostMessageW(Some(hwnd), WM_APP_QUIT, WPARAM(0), LPARAM(0))?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_words_handles_negative_coordinates() {
        let packed = ((-200i32 as u16 as usize) << 16) | (-1920i32 as u16 as usize);
        assert_eq!(signed_words(packed), (-1920, -200));
    }
}
