//! Resources embedded in screench.exe. build.rs includes this file too,
//! so the ids and asset paths are defined in one place.

#![allow(dead_code)] // build.rs uses only some items

/// Application icon (Explorer, Task Manager, settings window).
pub const ICON_APP: u16 = 1;
/// White tray glyph, for a dark taskbar.
pub const ICON_TRAY_DARK: u16 = 2;
/// Near-black tray glyph, for a light taskbar.
pub const ICON_TRAY_LIGHT: u16 = 3;

/// Icon files, relative to the crate root.
pub const ICONS: [(u16, &str); 3] = [
    (ICON_APP, "assets/screench.ico"),
    (ICON_TRAY_DARK, "assets/tray-dark.ico"),
    (ICON_TRAY_LIGHT, "assets/tray-light.ico"),
];
