//! Change notifications for the app folder, used to hot-reload config.toml.

use std::path::Path;

use anyhow::Result;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::core::HSTRING;

/// A waitable handle, signalled when a file in the folder is written,
/// created or renamed. Call `rearm` after each signal.
pub struct FolderWatch(HANDLE);

impl FolderWatch {
    pub fn new(dir: &Path) -> Result<FolderWatch> {
        let h = unsafe {
            FindFirstChangeNotificationW(
                &HSTRING::from(dir.as_os_str()),
                false,
                FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
            )?
        };
        Ok(FolderWatch(h))
    }

    pub fn handle(&self) -> HANDLE {
        self.0
    }

    pub fn rearm(&self) {
        unsafe {
            let _ = FindNextChangeNotification(self.0);
        }
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}
