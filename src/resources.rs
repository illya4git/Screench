//! Resources embedded in screench.exe. build.rs includes this file too,
//! so ids and asset paths are defined in one place.

#![allow(dead_code)] // build.rs uses only some items

/// Application icon (Explorer, Task Manager, settings window).
pub const ICON_APP: u16 = 1;
pub const APP_ICON_FILE: &str = "assets/screench.ico";

/// A built-in tray icon: a white glyph for dark taskbars and a dark one
/// for light taskbars, each an .ico with every tray size (16–64 px).
#[derive(Debug, PartialEq, Eq)]
pub struct TrayPreset {
    /// Value of `tray.icon` in config.toml.
    pub name: &'static str,
    /// Shown in the settings window.
    pub label: &'static str,
    /// (resource id, file relative to the crate root)
    pub dark_taskbar: (u16, &'static str),
    pub light_taskbar: (u16, &'static str),
}

/// To add a preset: put its two .ico files in assets/tray/ (`<name>-dark.ico`
/// for dark taskbars, i.e. a light glyph; `<name>-light.ico` for light ones)
/// and add an entry here with fresh ids. The first preset is the default.
pub const TRAY_PRESETS: &[TrayPreset] = &[
    TrayPreset {
        name: "brackets",
        label: "Brackets",
        dark_taskbar: (2, "assets/tray/brackets-dark.ico"),
        light_taskbar: (3, "assets/tray/brackets-light.ico"),
    },
    TrayPreset {
        name: "battery",
        label: "Battery",
        dark_taskbar: (4, "assets/tray/battery-dark.ico"),
        light_taskbar: (5, "assets/tray/battery-light.ico"),
    },
    TrayPreset {
        name: "bluetooth",
        label: "Bluetooth",
        dark_taskbar: (6, "assets/tray/bluetooth-dark.ico"),
        light_taskbar: (7, "assets/tray/bluetooth-light.ico"),
    },
    TrayPreset {
        name: "ethernet",
        label: "Ethernet",
        dark_taskbar: (8, "assets/tray/ethernet-dark.ico"),
        light_taskbar: (9, "assets/tray/ethernet-light.ico"),
    },
    TrayPreset {
        name: "sound",
        label: "Sound",
        dark_taskbar: (10, "assets/tray/sound-dark.ico"),
        light_taskbar: (11, "assets/tray/sound-light.ico"),
    },
    TrayPreset {
        name: "update",
        label: "Update",
        dark_taskbar: (12, "assets/tray/update-dark.ico"),
        light_taskbar: (13, "assets/tray/update-light.ico"),
    },
    TrayPreset {
        name: "wifi",
        label: "Wi-Fi",
        dark_taskbar: (14, "assets/tray/wifi-dark.ico"),
        light_taskbar: (15, "assets/tray/wifi-light.ico"),
    },
];

pub fn tray_preset(name: &str) -> Option<&'static TrayPreset> {
    TRAY_PRESETS.iter().find(|p| p.name == name)
}

/// Every icon to embed: (resource id, file).
pub fn icons() -> Vec<(u16, &'static str)> {
    let mut all = vec![(ICON_APP, APP_ICON_FILE)];
    for p in TRAY_PRESETS {
        all.push(p.dark_taskbar);
        all.push(p.light_taskbar);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_names_are_unique() {
        let ids: Vec<u16> = icons().iter().map(|(id, _)| *id).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "duplicate resource id");
        let mut names: Vec<&str> = TRAY_PRESETS.iter().map(|p| p.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), TRAY_PRESETS.len(), "duplicate preset name");
        assert!(tray_preset("custom").is_none(), "\"custom\" is reserved");
    }
}
