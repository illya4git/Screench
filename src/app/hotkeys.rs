//! The global hotkeys the resident process holds.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};

use crate::config::{Action, Hotkeys};

/// Hotkey ids are 1-based positions in `Action::ALL`.
fn hotkey_id(action: Action) -> i32 {
    Action::ALL.iter().position(|a| *a == action).unwrap() as i32 + 1
}

pub fn action_for_id(id: usize) -> Option<Action> {
    id.checked_sub(1).and_then(|i| Action::ALL.get(i)).copied()
}

/// Registered hotkeys; released on `replace` and on drop.
pub struct Registrations {
    hwnd: HWND,
    ids: Vec<i32>,
}

impl Registrations {
    pub fn new(hwnd: HWND) -> Registrations {
        Registrations {
            hwnd,
            ids: Vec::new(),
        }
    }

    /// Release the current hotkeys and register `hotkeys` instead. A binding
    /// taken by another app is logged and skipped; the rest still work.
    pub fn replace(&mut self, hotkeys: &Hotkeys) {
        self.release();
        let bindings = match hotkeys.parse() {
            Ok(b) => b,
            Err(e) => {
                tracing::error!("hotkeys not registered: {e:#}");
                return;
            }
        };
        for (action, hk) in bindings {
            let id = hotkey_id(action);
            let mods = HOT_KEY_MODIFIERS(hk.mods) | MOD_NOREPEAT;
            match unsafe { RegisterHotKey(Some(self.hwnd), id, mods, hk.vk) } {
                Ok(()) => {
                    tracing::info!("hotkey {} = {hk}", action.name());
                    self.ids.push(id);
                }
                Err(e) => tracing::error!(
                    "hotkey {} = {hk} is taken by another app or Windows: {}",
                    action.name(),
                    e.message()
                ),
            }
        }
    }

    fn release(&mut self) {
        for id in self.ids.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
    }
}

impl Drop for Registrations {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for action in Action::ALL {
            assert_eq!(action_for_id(hotkey_id(action) as usize), Some(action));
        }
        assert_eq!(action_for_id(0), None);
        assert_eq!(action_for_id(Action::ALL.len() + 1), None);
    }
}
