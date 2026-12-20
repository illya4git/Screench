//! Key names as printed by the user's keyboard layout.
//!
//! Hotkeys are stored by virtual-key code with US names ("Ctrl+Alt+["),
//! which is what Windows binds. For display, letter and punctuation keys
//! are named by the character the active layout types on them instead
//! (`[` is `Х` in Ukrainian). Other keys keep their names.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, HKL, MAPVK_VK_TO_VSC, MapVirtualKeyExW, ToUnicodeEx,
};

/// Don't touch the keyboard's dead-key state while asking (Windows 10 1607+).
const TO_UNICODE_NO_STATE_CHANGE: u32 = 0x4;

/// The layout active for the calling thread.
pub fn current_layout() -> HKL {
    unsafe { GetKeyboardLayout(0) }
}

/// Keys whose meaning is a character: letters and OEM punctuation.
fn is_character_key(vk: u32) -> bool {
    matches!(vk, 0x41..=0x5A | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

/// The character `layout` types for `vk` without modifiers, uppercased;
/// `None` for keys that aren't character keys or type nothing visible.
pub fn key_label(vk: u32, layout: HKL) -> Option<String> {
    if !is_character_key(vk) {
        return None;
    }
    let mut buf = [0u16; 8];
    let n = unsafe {
        let scan = MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, Some(layout));
        ToUnicodeEx(
            vk,
            scan,
            &[0; 256],
            &mut buf,
            TO_UNICODE_NO_STATE_CHANGE,
            Some(layout),
        )
    };
    // Negative means a dead key; the buffer still holds its spacing form.
    let len = (n.unsigned_abs() as usize).min(buf.len());
    let text: String = String::from_utf16_lossy(&buf[..len]).to_uppercase();
    (!text.is_empty() && !text.chars().any(|c| c.is_control() || c.is_whitespace())).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList;

    /// Layouts the user already has installed; tests never load new ones.
    fn installed(language: u16) -> Option<HKL> {
        let mut list = [HKL::default(); 32];
        let n = unsafe { GetKeyboardLayoutList(Some(&mut list)) }.max(0) as usize;
        list[..n]
            .iter()
            .copied()
            .find(|h| (h.0 as usize & 0xFFFF) as u16 == language)
    }

    #[test]
    fn non_character_keys_keep_their_names() {
        let layout = current_layout();
        for vk in [0x0D, 0x2C, 0x70, 0x7C, 0x31, 0x61] {
            assert_eq!(key_label(vk, layout), None, "vk {vk:#x}");
        }
    }

    #[test]
    fn us_layout_names() {
        let Some(us) = installed(0x0409) else { return };
        assert_eq!(key_label(0x41, us).as_deref(), Some("A"));
        assert_eq!(key_label(0xDB, us).as_deref(), Some("["));
        assert_eq!(key_label(0xDE, us).as_deref(), Some("'"));
    }

    #[test]
    fn ukrainian_layout_names() {
        let Some(uk) = installed(0x0422) else { return };
        assert_eq!(key_label(0x41, uk).as_deref(), Some("Ф"));
        assert_eq!(key_label(0xDB, uk).as_deref(), Some("Х"));
        assert_eq!(key_label(0xDD, uk).as_deref(), Some("Ї"));
    }
}
