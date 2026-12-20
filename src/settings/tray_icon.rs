//! Custom tray icons: a file picked in Settings is copied into the app
//! folder, so moving or deleting the original can't break the tray.
//!
//! Each import gets a new name (`tray-custom-<n>.ico`). That changes
//! config.toml, which is what makes the running app reload the icon, even
//! when the same file is picked again after being edited.

use std::path::Path;

use anyhow::{Context, Result, bail};

const PREFIX: &str = "tray-custom-";

/// Check `source` looks like an .ico file and copy it into `app_dir`.
/// Returns the new file's name, for `tray.custom_icon`.
pub fn import(app_dir: &Path, source: &Path) -> Result<String> {
    let bytes = std::fs::read(source).with_context(|| format!("reading {}", source.display()))?;
    // ICONDIR header: reserved 0, type 1 (icon), at least one image.
    if bytes.len() <= 6 || bytes[..4] != [0, 0, 1, 0] || bytes[4..6] == [0, 0] {
        bail!("{} is not an .ico file", source.display());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let name = format!("{PREFIX}{stamp}.ico");
    let target = app_dir.join(&name);
    std::fs::write(&target, &bytes).with_context(|| format!("writing {}", target.display()))?;
    Ok(name)
}

/// Delete earlier imports, keeping the listed file names.
pub fn remove_unused(app_dir: &Path, keep: &[&str]) {
    let Ok(entries) = std::fs::read_dir(app_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(PREFIX) && !keep.contains(&name.as_str()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("screench-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_valid_files_and_rejects_others() {
        let src = temp_dir("src");
        let app = temp_dir("app");
        let ico = src.join("mine.ICO");
        std::fs::write(&ico, include_bytes!("../../assets/tray/brackets-dark.ico")).unwrap();
        let name = import(&app, &ico).unwrap();
        assert!(name.starts_with(PREFIX) && name.ends_with(".ico"), "{name}");
        assert!(app.join(&name).is_file());

        let fake = src.join("fake.ico");
        std::fs::write(&fake, b"nope").unwrap();
        assert!(import(&app, &fake).is_err());

        std::fs::write(app.join(format!("{PREFIX}1.ico")), b"old").unwrap();
        std::fs::write(app.join("config.toml"), b"").unwrap();
        remove_unused(&app, &[&name]);
        let left: Vec<_> = std::fs::read_dir(&app)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left.contains(&name) && left.contains(&"config.toml".to_string()));
        let _ = std::fs::remove_dir_all(src);
        let _ = std::fs::remove_dir_all(app);
    }
}
