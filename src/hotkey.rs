//! Hotkey specs like `Ctrl+Alt+[` or `PrintScreen`, parsed into Win32
//! modifier flags and virtual-key codes. Pure logic, no Win32 calls.
//!
//! Punctuation keys map to US-layout OEM virtual keys; on other layouts the
//! same physical key may print a different character.

use std::fmt;

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

const MODIFIERS: &[(&str, u32)] = &[
    ("Ctrl", MOD_CONTROL),
    ("Alt", MOD_ALT),
    ("Shift", MOD_SHIFT),
    ("Win", MOD_WIN),
];

const MODIFIER_ALIASES: &[(&str, u32)] = &[
    ("control", MOD_CONTROL),
    ("super", MOD_WIN),
    ("meta", MOD_WIN),
];

/// Canonical names for non-alphanumeric keys. Letters, digits, F1–F24 and
/// Num0–Num9 are handled by pattern in `key_from_name`/`key_name`.
const NAMED_KEYS: &[(&str, u32)] = &[
    ("Backspace", 0x08),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Pause", 0x13),
    ("Esc", 0x1B),
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("PrintScreen", 0x2C),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Menu", 0x5D),
    ("NumMultiply", 0x6A),
    ("NumAdd", 0x6B),
    ("NumSubtract", 0x6D),
    ("NumDecimal", 0x6E),
    ("NumDivide", 0x6F),
    ("ScrollLock", 0x91),
    (";", 0xBA),
    ("=", 0xBB),
    (",", 0xBC),
    ("-", 0xBD),
    (".", 0xBE),
    ("/", 0xBF),
    ("`", 0xC0),
    ("[", 0xDB),
    ("\\", 0xDC),
    ("]", 0xDD),
    ("'", 0xDE),
];

const KEY_ALIASES: &[(&str, u32)] = &[
    ("return", 0x0D),
    ("escape", 0x1B),
    ("pgup", 0x21),
    ("pgdn", 0x22),
    ("pgdown", 0x22),
    ("prtsc", 0x2C),
    ("printscr", 0x2C),
    ("ins", 0x2D),
    ("del", 0x2E),
];

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    UnknownPart(String),
    NoKey,
    MultipleKeys,
    DuplicateModifier(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => f.write_str("empty hotkey"),
            ParseError::UnknownPart(p) => write!(f, "unknown key or modifier `{p}`"),
            ParseError::NoKey => f.write_str("hotkey has modifiers but no key"),
            ParseError::MultipleKeys => f.write_str("hotkey has more than one non-modifier key"),
            ParseError::DuplicateModifier(m) => write!(f, "modifier `{m}` repeated"),
        }
    }
}

impl std::error::Error for ParseError {}

fn modifier_from_name(s: &str) -> Option<u32> {
    MODIFIERS
        .iter()
        .chain(MODIFIER_ALIASES)
        .find(|(n, _)| n.eq_ignore_ascii_case(s))
        .map(|&(_, m)| m)
}

fn key_from_name(s: &str) -> Option<u32> {
    let upper = s.to_ascii_uppercase();
    let b = upper.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) {
        return Some(b[0] as u32);
    }
    // Any other key, by virtual-key code: `VK0x7E`.
    if let Some(hex) = upper.strip_prefix("VK0X") {
        return u32::from_str_radix(hex, 16)
            .ok()
            .filter(|vk| (0x08..=0xFE).contains(vk) && !is_modifier_vk(*vk));
    }
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&n)
    {
        return Some(0x70 + n - 1);
    }
    if let Some(n) = upper
        .strip_prefix("NUM")
        .and_then(|n| n.parse::<u32>().ok())
        && n <= 9
    {
        return Some(0x60 + n);
    }
    NAMED_KEYS
        .iter()
        .chain(KEY_ALIASES)
        .find(|(n, _)| n.eq_ignore_ascii_case(s))
        .map(|&(_, vk)| vk)
}

/// Shift, Ctrl, Alt and Win keys, generic and left/right variants.
pub fn is_modifier_vk(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Canonical display name for a virtual-key code, if it is one we support.
pub fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(vk as u8).to_string()),
        0x60..=0x69 => Some(format!("Num{}", vk - 0x60)),
        0x70..=0x87 => Some(format!("F{}", vk - 0x70 + 1)),
        _ => NAMED_KEYS
            .iter()
            .find(|&&(_, v)| v == vk)
            .map(|(n, _)| n.to_string()),
    }
}

impl std::str::FromStr for Hotkey {
    type Err = ParseError;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let spec = spec.trim();
        if spec.is_empty() {
            return Err(ParseError::Empty);
        }
        let mut mods = 0;
        let mut vk = None;
        for part in spec.split('+').map(str::trim) {
            if let Some(m) = modifier_from_name(part) {
                if mods & m != 0 {
                    return Err(ParseError::DuplicateModifier(part.to_string()));
                }
                mods |= m;
            } else if let Some(k) = key_from_name(part) {
                if vk.replace(k).is_some() {
                    return Err(ParseError::MultipleKeys);
                }
            } else {
                return Err(ParseError::UnknownPart(part.to_string()));
            }
        }
        vk.map(|vk| Hotkey { mods, vk }).ok_or(ParseError::NoKey)
    }
}

impl Hotkey {
    /// Like `Display`, but `key_label` may name the key instead, e.g. with
    /// the character the current keyboard layout prints on it.
    pub fn display_with(&self, key_label: impl Fn(u32) -> Option<String>) -> String {
        let mut out = String::new();
        for (name, m) in MODIFIERS {
            if self.mods & m != 0 {
                out.push_str(name);
                out.push('+');
            }
        }
        match key_label(self.vk).or_else(|| key_name(self.vk)) {
            Some(n) => out.push_str(&n),
            None => out.push_str(&format!("VK0x{:02X}", self.vk)),
        }
        out
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, m) in MODIFIERS {
            if self.mods & m != 0 {
                write!(f, "{name}+")?;
            }
        }
        match key_name(self.vk) {
            Some(n) => f.write_str(&n),
            None => write!(f, "VK0x{:02X}", self.vk),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(s: &str) -> Hotkey {
        s.parse().unwrap()
    }

    #[test]
    fn parses_defaults() {
        assert_eq!(
            hk("Ctrl+Alt+["),
            Hotkey {
                mods: MOD_CONTROL | MOD_ALT,
                vk: 0xDB
            }
        );
        assert_eq!(
            hk("Ctrl+Alt+]"),
            Hotkey {
                mods: MOD_CONTROL | MOD_ALT,
                vk: 0xDD
            }
        );
        assert_eq!(
            hk("Ctrl+Alt+Enter"),
            Hotkey {
                mods: MOD_CONTROL | MOD_ALT,
                vk: 0x0D
            }
        );
    }

    #[test]
    fn single_keys_allowed() {
        assert_eq!(hk("PrintScreen"), Hotkey { mods: 0, vk: 0x2C });
        assert_eq!(hk("F13"), Hotkey { mods: 0, vk: 0x7C });
        assert_eq!(hk("F24"), Hotkey { mods: 0, vk: 0x87 });
        assert_eq!(hk("a"), Hotkey { mods: 0, vk: 0x41 });
        // Keys without a name round-trip through their code.
        let oem_102 = Hotkey {
            mods: MOD_CONTROL,
            vk: 0xE2,
        };
        assert_eq!(oem_102.to_string(), "Ctrl+VK0xE2");
        assert_eq!(hk("Ctrl+vk0xe2"), oem_102);
        assert!(
            "VK0xA2".parse::<Hotkey>().is_err(),
            "modifier keys can't be the key"
        );
    }

    #[test]
    fn case_whitespace_and_aliases() {
        assert_eq!(
            hk(" control + shift + prtsc "),
            hk("Ctrl+Shift+PrintScreen")
        );
        assert_eq!(
            hk("super+num7"),
            Hotkey {
                mods: MOD_WIN,
                vk: 0x67
            }
        );
    }

    #[test]
    fn display_round_trips_canonically() {
        for s in [
            "Ctrl+Alt+[",
            "Shift+Win+F12",
            "PrintScreen",
            "Ctrl+Num0",
            "Alt+\\",
            "Ctrl+Alt+Shift+Win+Z",
        ] {
            assert_eq!(hk(s).to_string(), s);
        }
        assert_eq!(hk("shift+ctrl+x").to_string(), "Ctrl+Shift+X");
    }

    #[test]
    fn display_with_custom_key_labels() {
        let label = |vk| (vk == 0xDB).then(|| "Х".to_string());
        assert_eq!(hk("Ctrl+Alt+[").display_with(label), "Ctrl+Alt+Х");
        assert_eq!(hk("Ctrl+Alt+F13").display_with(label), "Ctrl+Alt+F13");
        assert_eq!(hk("Shift+Win+Z").display_with(|_| None), "Shift+Win+Z");
    }

    #[test]
    fn rejects_bad_specs() {
        assert_eq!("".parse::<Hotkey>(), Err(ParseError::Empty));
        assert_eq!("Ctrl+Alt".parse::<Hotkey>(), Err(ParseError::NoKey));
        assert_eq!("A+B".parse::<Hotkey>(), Err(ParseError::MultipleKeys));
        assert_eq!(
            "Ctrl+Ctrl+A".parse::<Hotkey>(),
            Err(ParseError::DuplicateModifier("Ctrl".into()))
        );
        assert_eq!(
            "Hyper+A".parse::<Hotkey>(),
            Err(ParseError::UnknownPart("Hyper".into()))
        );
        assert_eq!(
            "F25".parse::<Hotkey>(),
            Err(ParseError::UnknownPart("F25".into()))
        );
    }
}
