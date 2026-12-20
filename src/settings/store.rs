//! Writing settings back to config.toml without losing its comments or
//! anything else the user put there: values are replaced in place.

use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{DocumentMut, Item, Table, Value};

use crate::config::{Config, DEFAULT_CONFIG};

/// Load for editing. Invalid values are kept so the window can show them;
/// a file that isn't TOML at all yields defaults and a warning.
pub fn load(path: &Path) -> (Config, Option<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Config::default(), None),
        Err(e) => {
            return (
                Config::default(),
                Some(format!("Couldn't read config.toml: {e}")),
            );
        }
    };
    match toml::from_str(&text) {
        Ok(c) => (c, None),
        Err(e) => (
            Config::default(),
            Some(format!(
                "config.toml couldn't be parsed, showing defaults. Changing anything here will rewrite it.\n{}",
                e.message()
            )),
        ),
    }
}

fn set(doc: &mut DocumentMut, table: &str, key: &str, value: impl Into<Value>) {
    if !doc.contains_table(table) {
        doc.insert(table, Item::Table(Table::new()));
    }
    let table = doc[table].as_table_mut().expect("checked above");
    let mut value = value.into();
    match table.get_mut(key) {
        Some(Item::Value(old)) => {
            // Keep the spacing and trailing comment around the old value.
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        _ => {
            table.insert(key, Item::Value(value));
        }
    }
}

/// Apply `config` to the TOML text, keeping everything else as it was.
pub fn update_text(text: &str, config: &Config) -> String {
    let mut doc: DocumentMut = text.parse().unwrap_or_else(|_| {
        DEFAULT_CONFIG
            .parse()
            .expect("default config is valid TOML")
    });
    let h = &config.hotkeys;
    set(&mut doc, "hotkeys", "corner_a", h.corner_a.as_str());
    set(&mut doc, "hotkeys", "corner_b", h.corner_b.as_str());
    set(&mut doc, "hotkeys", "capture", h.capture.as_str());
    let o = &config.output;
    set(&mut doc, "output", "clipboard", o.clipboard);
    set(&mut doc, "output", "file", o.file);
    set(&mut doc, "output", "directory", o.directory.as_str());
    set(&mut doc, "output", "filename", o.filename.as_str());
    doc.to_string()
}

/// Write atomically: a temp file renamed over the original, so the running
/// app never reads a half-written file.
pub fn save(path: &Path, config: &Config) -> Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_else(|_| DEFAULT_CONFIG.to_string());
    let new = update_text(&old, config);
    if new == old {
        return Ok(());
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, &new).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_comments_and_formatting() {
        let mut c = Config::default();
        c.hotkeys.capture = "PrintScreen".into();
        c.output.clipboard = false;
        let out = update_text(DEFAULT_CONFIG, &c);
        assert!(out.contains("capture = \"PrintScreen\""), "{out}");
        assert!(out.contains("clipboard = false"));
        // Every comment line survives.
        for line in DEFAULT_CONFIG.lines().filter(|l| l.starts_with('#')) {
            assert!(out.contains(line), "lost comment: {line}");
        }
        let parsed: Config = toml::from_str(&out).unwrap();
        assert_eq!(parsed, c);
    }

    #[test]
    fn unchanged_config_is_byte_identical() {
        assert_eq!(
            update_text(DEFAULT_CONFIG, &Config::default()),
            DEFAULT_CONFIG
        );
    }

    #[test]
    fn fills_in_missing_tables_and_keys() {
        let out = update_text("[output]\nfile = false # mine\n", &Config::default());
        assert!(out.contains("file = true # mine"), "{out}");
        let parsed: Config = toml::from_str(&out).unwrap();
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn broken_file_is_replaced_with_commented_default() {
        let out = update_text("this is [not toml", &Config::default());
        assert_eq!(out, DEFAULT_CONFIG);
    }
}
