//! config.toml: format, defaults, parsing and validation.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::format::{Item, StrftimeItems};
use serde::{Deserialize, Serialize};

use crate::hotkey::Hotkey;

pub const DEFAULT_CONFIG: &str = r#"# Screench configuration.
# Hotkeys: modifiers Ctrl, Alt, Shift, Win joined with "+", then one key.
# Keys: A-Z, 0-9, F1-F24, Num0-Num9, PrintScreen, Enter, Space, Tab, Esc,
# Insert, Delete, Home, End, PageUp, PageDown, arrows, Pause, ScrollLock,
# and punctuation ; = , - . / ` [ \ ] '
# A bare key (no modifiers) is allowed but is then swallowed system-wide.

[hotkeys]
corner_a = "Ctrl+Alt+["
corner_b = "Ctrl+Alt+]"
capture = "Ctrl+Alt+Enter"

[output]
clipboard = true
file = true
# Folder for saved shots. Empty means Pictures\Screench.
directory = ""
# strftime pattern, without extension. ".png" is appended; "_2", "_3"...
# are added if the name is taken.
filename = "%Y-%m-%d_%H-%M-%S"
"#;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[derive(Default)]
pub struct Config {
    pub hotkeys: Hotkeys,
    pub output: Output,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hotkeys {
    pub corner_a: String,
    pub corner_b: String,
    pub capture: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Output {
    pub clipboard: bool,
    pub file: bool,
    pub directory: String,
    pub filename: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys {
            corner_a: "Ctrl+Alt+[".into(),
            corner_b: "Ctrl+Alt+]".into(),
            capture: "Ctrl+Alt+Enter".into(),
        }
    }
}

impl Default for Output {
    fn default() -> Self {
        Output {
            clipboard: true,
            file: true,
            directory: String::new(),
            filename: "%Y-%m-%d_%H-%M-%S".into(),
        }
    }
}

/// The bindable actions, in display order. Adding one means: a variant
/// here, its `name`/`label`, a field in `Hotkeys` (with a default and a
/// line in DEFAULT_CONFIG), its arms in `spec`/`spec_mut`, and handling
/// it in `app`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    CornerA,
    CornerB,
    Capture,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::CornerA, Action::CornerB, Action::Capture];

    /// Key in config.toml.
    pub fn name(self) -> &'static str {
        match self {
            Action::CornerA => "corner_a",
            Action::CornerB => "corner_b",
            Action::Capture => "capture",
        }
    }

    /// Human-readable name for the settings window.
    pub fn label(self) -> &'static str {
        match self {
            Action::CornerA => "Set corner A",
            Action::CornerB => "Set corner B",
            Action::Capture => "Capture",
        }
    }
}

impl Hotkeys {
    pub fn spec(&self, action: Action) -> &str {
        match action {
            Action::CornerA => &self.corner_a,
            Action::CornerB => &self.corner_b,
            Action::Capture => &self.capture,
        }
    }

    pub fn spec_mut(&mut self, action: Action) -> &mut String {
        match action {
            Action::CornerA => &mut self.corner_a,
            Action::CornerB => &mut self.corner_b,
            Action::Capture => &mut self.capture,
        }
    }

    /// Parse all bindings; fails on the first bad spec or on duplicates.
    pub fn parse(&self) -> Result<Vec<(Action, Hotkey)>> {
        let mut out: Vec<(Action, Hotkey)> = Vec::with_capacity(Action::ALL.len());
        for action in Action::ALL {
            let hk: Hotkey = self
                .spec(action)
                .parse()
                .with_context(|| format!("hotkeys.{}", action.name()))?;
            if let Some((other, _)) = out.iter().find(|(_, h)| *h == hk) {
                bail!(
                    "hotkeys.{} and hotkeys.{} are both {hk}",
                    other.name(),
                    action.name()
                );
            }
            out.push((action, hk));
        }
        Ok(out)
    }
}

impl Output {
    pub fn directory(&self) -> Result<PathBuf> {
        if self.directory.trim().is_empty() {
            let pictures = dirs::picture_dir().context("Pictures folder not found")?;
            Ok(pictures.join("Screench"))
        } else {
            Ok(PathBuf::from(self.directory.trim()))
        }
    }

    /// File stem for a shot taken at `time`.
    pub fn file_stem(&self, time: &chrono::DateTime<chrono::Local>) -> Result<String> {
        let items: Vec<Item> = StrftimeItems::new(&self.filename).collect();
        if items.iter().any(|i| matches!(i, Item::Error)) {
            bail!(
                "output.filename `{}` is not a valid strftime pattern",
                self.filename
            );
        }
        let stem = time.format_with_items(items.into_iter()).to_string();
        if stem.trim().is_empty() {
            bail!("output.filename produces an empty name");
        }
        if let Some(c) = stem
            .chars()
            .find(|c| r#"<>:"/\|?*"#.contains(*c) || c.is_control())
        {
            bail!("output.filename produces `{stem}`, which contains invalid character {c:?}");
        }
        Ok(stem)
    }
}

impl Config {
    /// Check everything that can only fail at use time, so mistakes surface at load.
    pub fn validate(&self) -> Result<()> {
        self.hotkeys.parse()?;
        self.output.file_stem(&chrono::Local::now())?;
        if self.output.file {
            self.output.directory()?;
        }
        Ok(())
    }
}

/// Create the config file with defaults if it doesn't exist.
pub fn ensure_exists(path: &Path) -> Result<()> {
    if !path.exists() {
        std::fs::write(path, DEFAULT_CONFIG)
            .with_context(|| format!("creating {}", path.display()))?;
    }
    Ok(())
}

pub fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

/// Parse and validate config text.
pub fn parse(text: &str) -> Result<Config> {
    let config: Config = toml::from_str(text)?;
    config.validate()?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn default_file_matches_default_struct() {
        let parsed: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        assert_eq!(parsed, Config::default());
        parsed.validate().unwrap();
    }

    #[test]
    fn missing_fields_take_defaults() {
        let c: Config = toml::from_str("[output]\nclipboard = false\n").unwrap();
        assert!(!c.output.clipboard);
        assert!(c.output.file);
        assert_eq!(c.hotkeys, Hotkeys::default());
    }

    #[test]
    fn unknown_fields_rejected() {
        assert!(toml::from_str::<Config>("[output]\nclipbaord = false\n").is_err());
    }

    #[test]
    fn duplicate_hotkeys_rejected() {
        let h = Hotkeys {
            capture: "ctrl+alt+[".into(),
            ..Default::default()
        };
        let err = h.parse().unwrap_err().to_string();
        assert!(err.contains("corner_a") && err.contains("capture"), "{err}");
    }

    #[test]
    fn file_stem_formats_and_validates() {
        let t = chrono::Local
            .with_ymd_and_hms(2026, 12, 20, 9, 5, 7)
            .unwrap();
        let mut o = Output::default();
        assert_eq!(o.file_stem(&t).unwrap(), "2026-12-20_09-05-07");
        o.filename = "%H:%M".into();
        assert!(o.file_stem(&t).is_err());
        o.filename = "%Q".into();
        assert!(o.file_stem(&t).is_err());
    }
}
