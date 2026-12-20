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

/// Same TOML value, ignoring how it's written (quotes, escapes, spacing).
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.value() == y.value(),
        (Value::Boolean(x), Value::Boolean(y)) => x.value() == y.value(),
        (Value::Integer(x), Value::Integer(y)) => x.value() == y.value(),
        (Value::Float(x), Value::Float(y)) => x.value() == y.value(),
        _ => a.to_string().trim() == b.to_string().trim(),
    }
}

/// Copy every value from `src` into `dst`. Values that didn't change are
/// left untouched; changed ones keep their surrounding spacing and comment.
fn merge(dst: &mut Table, src: &Table) {
    for (key, item) in src.iter() {
        match item {
            Item::Table(sub) => {
                if !dst.get(key).is_some_and(Item::is_table) {
                    dst.insert(key, Item::Table(Table::new()));
                }
                merge(dst[key].as_table_mut().expect("ensured above"), sub);
            }
            Item::Value(new) => match dst.get_mut(key) {
                Some(Item::Value(old)) if same_value(old, new) => {}
                Some(Item::Value(old)) => {
                    let decor = old.decor().clone();
                    *old = new.clone();
                    *old.decor_mut() = decor;
                }
                _ => {
                    let mut new = new.clone();
                    new.decor_mut().clear();
                    dst.insert(key, Item::Value(new));
                }
            },
            _ => {}
        }
    }
}

/// Apply `config` to the TOML text, keeping everything else as it was.
/// Generic over the config's fields: new settings need no changes here.
pub fn update_text(text: &str, config: &Config) -> String {
    let mut doc: DocumentMut = text.parse().unwrap_or_else(|_| {
        DEFAULT_CONFIG
            .parse()
            .expect("default config is valid TOML")
    });
    let fresh: DocumentMut = toml::to_string(config)
        .expect("config serializes")
        .parse()
        .expect("serialized config is valid TOML");
    merge(doc.as_table_mut(), fresh.as_table());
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
    fn unchanged_values_keep_their_spelling() {
        let text = "[output]\ndirectory = 'D:\\Shots'\n";
        let mut c: Config = toml::from_str(text).unwrap();
        assert_eq!(c.output.directory, r"D:\Shots");
        assert!(update_text(text, &c).contains(r"directory = 'D:\Shots'"));
        c.output.directory = r"E:\New".into();
        let out = update_text(text, &c);
        let parsed: Config = toml::from_str(&out).unwrap();
        assert_eq!(parsed.output.directory, r"E:\New", "{out}");
    }

    #[test]
    fn broken_file_is_replaced_with_commented_default() {
        let out = update_text("this is [not toml", &Config::default());
        assert_eq!(out, DEFAULT_CONFIG);
    }
}
