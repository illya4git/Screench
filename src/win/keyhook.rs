//! Records one hotkey combination with a low-level keyboard hook.
//!
//! Runs in a windowless helper process (`screench.exe --record-hotkey`):
//! Windows doesn't call a process's low-level hook for keys aimed at that
//! same process's focused window, so the settings window can't host it.
//!
//! A hook (rather than window key events) sees every key Windows can bind:
//! PrintScreen, F13–F24, the Win key, and so on, as raw virtual-key codes.
//! Keys pressed while recording are swallowed, so Win doesn't open Start
//! and Alt doesn't activate menus. The result is reported once every
//! swallowed key has been released, so no key-up leaks out afterwards.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, PostQuitMessage,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::hotkey::{Hotkey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, is_modifier_vk};

const VK_ESCAPE: u32 = 0x1B;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    Key(Hotkey),
    /// Esc pressed on its own.
    Cancelled,
}

fn modifier_flag(vk: u32) -> u32 {
    match vk {
        0x10 | 0xA0 | 0xA1 => MOD_SHIFT,
        0x11 | 0xA2 | 0xA3 => MOD_CONTROL,
        0x12 | 0xA4 | 0xA5 => MOD_ALT,
        0x5B | 0x5C => MOD_WIN,
        _ => 0,
    }
}

/// Pure state machine fed with key events; decides what to swallow.
#[derive(Default)]
pub struct Tracker {
    /// Keys whose key-down we swallowed: their key-up must be swallowed too.
    held: BTreeSet<u32>,
    result: Option<Recorded>,
}

impl Tracker {
    fn mods(&self) -> u32 {
        self.held.iter().fold(0, |m, &vk| m | modifier_flag(vk))
    }

    /// Returns (swallow this event, finished recording).
    pub fn key(&mut self, vk: u32, down: bool) -> (bool, bool) {
        if down {
            if self.result.is_none() && !is_modifier_vk(vk) && !self.held.contains(&vk) {
                let mods = self.mods();
                self.result = Some(if vk == VK_ESCAPE && mods == 0 {
                    Recorded::Cancelled
                } else {
                    Recorded::Key(Hotkey { mods, vk })
                });
            }
            self.held.insert(vk);
            (true, false)
        } else {
            // A key that was down before recording started: let its release through.
            if !self.held.remove(&vk) {
                return (false, false);
            }
            (true, self.result.is_some() && self.held.is_empty())
        }
    }

    pub fn result(&self) -> Option<Recorded> {
        self.result
    }
}

struct HookState {
    tracker: Tracker,
    tx: Sender<Recorded>,
    notify: Box<dyn Fn() + Send>,
}

/// The hook procedure has no user pointer; one recording at a time.
static STATE: Mutex<Option<HookState>> = Mutex::new(None);

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        if down || up {
            let mut guard = STATE.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(state) = guard.as_mut() {
                let (swallow, finished) = state.tracker.key(kb.vkCode, down);
                if finished {
                    if let Some(r) = state.tracker.result() {
                        let _ = state.tx.send(r);
                    }
                    (state.notify)();
                    unsafe { PostQuitMessage(0) };
                }
                if swallow {
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// An active recording. Dropping it stops the hook.
pub struct Recorder {
    rx: Receiver<Recorded>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    /// `notify` is called from the hook thread when a result is ready
    /// (e.g. to request a UI repaint).
    pub fn start(notify: impl Fn() + Send + 'static) -> Result<Recorder> {
        let (tx, rx) = channel();
        *STATE.lock().unwrap_or_else(|p| p.into_inner()) = Some(HookState {
            tracker: Tracker::default(),
            tx,
            notify: Box::new(notify),
        });

        let (ready_tx, ready_rx) = channel::<Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name("keyhook".into())
            .spawn(move || unsafe {
                let module = GetModuleHandleW(None).ok();
                let hook = match SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(hook_proc),
                    module.map(Into::into),
                    0,
                ) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(GetCurrentThreadId()));
                // Low-level hooks are called from this thread's message loop.
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
                let _ = UnhookWindowsHookEx(hook);
            })
            .context("spawning key hook thread")?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Recorder {
                rx,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                anyhow::bail!("installing keyboard hook failed: {e}")
            }
            Err(_) => anyhow::bail!("key hook thread exited"),
        }
    }

    /// Wait up to `timeout` for the combination.
    pub fn wait(&self, timeout: std::time::Duration) -> Option<Recorded> {
        self.rx.recv_timeout(timeout).ok()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        *STATE.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LCTRL: u32 = 0xA2;
    const RALT: u32 = 0xA5;
    const LWIN: u32 = 0x5B;
    const ENTER: u32 = 0x0D;

    #[test]
    fn combination_reported_after_full_release() {
        let mut t = Tracker::default();
        assert_eq!(t.key(LCTRL, true), (true, false));
        assert_eq!(t.key(RALT, true), (true, false));
        assert_eq!(t.key(ENTER, true), (true, false));
        assert_eq!(
            t.result(),
            Some(Recorded::Key(Hotkey {
                mods: MOD_CONTROL | MOD_ALT,
                vk: ENTER
            }))
        );
        assert_eq!(t.key(ENTER, false), (true, false));
        assert_eq!(t.key(RALT, false), (true, false));
        assert_eq!(t.key(LCTRL, false), (true, true));
    }

    #[test]
    fn first_key_wins_and_repeats_ignored() {
        let mut t = Tracker::default();
        t.key(LWIN, true);
        t.key(0x7C, true); // F13
        t.key(0x7C, true); // autorepeat
        t.key(0x41, true); // a second key doesn't replace the first
        assert_eq!(
            t.result(),
            Some(Recorded::Key(Hotkey {
                mods: MOD_WIN,
                vk: 0x7C
            }))
        );
    }

    #[test]
    fn bare_escape_cancels_but_modified_escape_binds() {
        let mut t = Tracker::default();
        t.key(VK_ESCAPE, true);
        assert_eq!(t.result(), Some(Recorded::Cancelled));

        let mut t = Tracker::default();
        t.key(LCTRL, true);
        t.key(VK_ESCAPE, true);
        assert_eq!(
            t.result(),
            Some(Recorded::Key(Hotkey {
                mods: MOD_CONTROL,
                vk: VK_ESCAPE
            }))
        );
    }

    #[test]
    fn releases_of_keys_held_before_recording_pass_through() {
        let mut t = Tracker::default();
        assert_eq!(t.key(ENTER, false), (false, false));
    }

    #[test]
    fn modifiers_alone_never_finish() {
        let mut t = Tracker::default();
        t.key(LCTRL, true);
        assert_eq!(t.key(LCTRL, false), (true, false));
        assert_eq!(t.result(), None);
    }
}
