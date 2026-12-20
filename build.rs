//! Embeds the icons from assets/ and version info into screench.exe.
//!
//! Writes a small .rc file and compiles it with llvm-rc (override with the
//! RC environment variable); lld-link takes the resulting .res directly.
//! The tray icon is loaded from these resources at runtime, so a missing
//! resource compiler fails the build rather than producing a broken exe.

#[path = "src/resources.rs"]
mod resources;

use std::path::{Path, PathBuf};
use std::process::Command;

fn rc_source(root: &Path) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let mut parts: Vec<u16> = version
        .split(['.', '-'])
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    parts.resize(4, 0);
    let numeric = parts
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let icons: String = resources::icons()
        .iter()
        .map(|(id, file)| {
            let path = root.join(file).display().to_string().replace('\\', "\\\\");
            format!("{id} ICON \"{path}\"\n")
        })
        .collect();
    format!(
        r#"{icons}
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Screench"
      VALUE "ProductName", "Screench"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "screench.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/resources.rs");
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-env-changed=RC");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc_path = out.join("screench.rc");
    let res_path = out.join("screench.res");
    std::fs::write(&rc_path, rc_source(&root)).unwrap();

    let rc = std::env::var("RC").unwrap_or_else(|_| "llvm-rc".into());
    let status = Command::new(&rc)
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .unwrap_or_else(|e| panic!("running {rc} failed ({e}); install LLVM or set RC"));
    assert!(status.success(), "{rc} failed: {status}");
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}
