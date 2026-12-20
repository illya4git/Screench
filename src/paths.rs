//! Where Screench keeps its files: `%APPDATA%\Screench\`.

use std::path::PathBuf;

use anyhow::{Context, Result};

pub const LOG_FILE_NAME: &str = "screench.log";
const OLD_LOG_FILE_NAME: &str = "screench.old.log";

pub struct Paths {
    pub dir: PathBuf,
    pub config: PathBuf,
    pub log: PathBuf,
    pub old_log: PathBuf,
}

impl Paths {
    /// Locate the app folder, creating it if needed.
    pub fn locate() -> Result<Paths> {
        let dir = dirs::config_dir()
            .context("%APPDATA% not found")?
            .join("Screench");
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Paths {
            config: dir.join("config.toml"),
            log: dir.join(LOG_FILE_NAME),
            old_log: dir.join(OLD_LOG_FILE_NAME),
            dir,
        })
    }
}
