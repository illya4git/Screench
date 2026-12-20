//! The tray icon's menu.

use anyhow::Result;
use windows::Win32::Foundation::HWND;

use crate::errors;
use crate::win::menu::{self, Item};

const MENU_MESSAGE_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    Settings,
    OpenLog,
    ClearErrors,
    Quit,
}

impl MenuCommand {
    const ALL: [MenuCommand; 4] = [
        MenuCommand::Settings,
        MenuCommand::OpenLog,
        MenuCommand::ClearErrors,
        MenuCommand::Quit,
    ];

    /// Menu item id; never 0, which means "nothing chosen".
    fn id(self) -> u32 {
        MenuCommand::ALL.iter().position(|c| *c == self).unwrap() as u32 + 1
    }

    fn from_id(id: u32) -> Option<MenuCommand> {
        MenuCommand::ALL.into_iter().find(|c| c.id() == id)
    }

    fn item(self, text: &str) -> Item {
        Item::Command {
            id: self.id(),
            text: text.into(),
        }
    }
}

/// One line, bounded length: menus don't wrap.
fn menu_text(message: &str) -> String {
    let flat: String = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MENU_MESSAGE_CHARS {
        flat
    } else {
        let mut cut: String = flat.chars().take(MENU_MESSAGE_CHARS - 1).collect();
        cut.push('…');
        cut
    }
}

fn items() -> Vec<Item> {
    let recent = errors::recent();
    let mut error_items: Vec<Item> = if recent.is_empty() {
        vec![Item::Disabled("No recent errors".into())]
    } else {
        recent
            .iter()
            .map(|e| {
                Item::Info(format!(
                    "{}\t{}",
                    menu_text(&e.message),
                    e.time.format("%H:%M")
                ))
            })
            .collect()
    };
    error_items.push(Item::Separator);
    error_items.push(MenuCommand::OpenLog.item("Open log file"));
    if !recent.is_empty() {
        error_items.push(MenuCommand::ClearErrors.item("Clear"));
    }
    let errors_label = if recent.is_empty() {
        "Recent errors".to_string()
    } else {
        format!("Recent errors ({})", recent.len())
    };
    vec![
        MenuCommand::Settings.item("Settings…"),
        Item::Submenu(errors_label, error_items),
        Item::Separator,
        MenuCommand::Quit.item("Quit"),
    ]
}

/// Show the menu at (x, y) and wait for a choice.
pub fn show(owner: HWND, x: i32, y: i32) -> Result<Option<MenuCommand>> {
    Ok(menu::track(owner, &items(), x, y)?.and_then(MenuCommand::from_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_text_flattens_and_truncates() {
        assert_eq!(menu_text("a\n  b\tc"), "a b c");
        let long = "x".repeat(200);
        let t = menu_text(&long);
        assert_eq!(t.chars().count(), MENU_MESSAGE_CHARS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn command_ids_round_trip_and_skip_zero() {
        for c in MenuCommand::ALL {
            assert_ne!(c.id(), 0);
            assert_eq!(MenuCommand::from_id(c.id()), Some(c));
        }
        assert_eq!(MenuCommand::from_id(0), None);
    }
}
