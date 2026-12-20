//! Checking whether a hotkey can be registered.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};

use crate::hotkey::Hotkey;

/// Probe id, outside the range the resident process uses.
const PROBE_ID: i32 = 0xB000;

/// True if no other app (or Windows) holds this combination right now.
/// Registers it on this thread for an instant, then releases it.
pub fn is_free(hk: Hotkey) -> bool {
    unsafe {
        let mods = HOT_KEY_MODIFIERS(hk.mods) | MOD_NOREPEAT;
        if RegisterHotKey(None, PROBE_ID, mods, hk.vk).is_ok() {
            let _ = UnregisterHotKey(None, PROBE_ID);
            true
        } else {
            false
        }
    }
}
