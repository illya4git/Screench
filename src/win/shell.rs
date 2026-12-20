//! Opening files in other applications.

use std::path::Path;

use anyhow::{Result, bail};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

fn execute(file: &HSTRING, params: Option<&HSTRING>) -> bool {
    let r = unsafe {
        match params {
            Some(p) => ShellExecuteW(None, w!("open"), file, p, None, SW_SHOWNORMAL),
            None => ShellExecuteW(None, w!("open"), file, None, None, SW_SHOWNORMAL),
        }
    };
    r.0 as usize > 32 // ShellExecute's documented success threshold
}

/// Open with the associated app; fall back to Notepad if there is none.
pub fn open(path: &Path) -> Result<()> {
    let file = HSTRING::from(path.as_os_str());
    if execute(&file, None) || execute(&HSTRING::from("notepad.exe"), Some(&quoted(path))) {
        return Ok(());
    }
    bail!("could not open {}", path.display())
}

/// Open in Notepad, whatever the file type's association is.
pub fn edit(path: &Path) -> Result<()> {
    if execute(&HSTRING::from("notepad.exe"), Some(&quoted(path))) {
        return Ok(());
    }
    bail!("could not open {} in Notepad", path.display())
}

fn quoted(path: &Path) -> HSTRING {
    HSTRING::from(format!("\"{}\"", path.display()))
}
