//! Embeds the app icon and version info into screench.exe.
//!
//! The icon is rendered from src/icon.rs (the same code that draws it at
//! runtime), packed into a multi-size .ico, and compiled with llvm-rc into
//! a .res that lld-link takes directly. Without llvm-rc the exe still
//! builds, just with the generic icon.

#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

use std::path::{Path, PathBuf};
use std::process::Command;

const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn png(size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&icon::app_icon_rgba(size)).unwrap();
    w.finish().unwrap();
    out
}

/// ICO container with PNG-compressed images (supported since Vista).
fn ico() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = SIZES.iter().map(|&s| (s, png(s))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]); // reserved, type = icon
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let dim = if *size >= 256 { 0 } else { *size as u8 }; // 0 means 256
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        out.extend_from_slice(data);
    }
    out
}

fn rc_source(ico: &Path) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let mut parts: Vec<u16> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let numeric = parts
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"1 ICON "{ico}"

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
"#,
        ico = ico.display().to_string().replace('\\', "\\\\"),
    )
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico_path = out.join("screench.ico");
    std::fs::write(&ico_path, ico()).unwrap();
    let rc_path = out.join("screench.rc");
    std::fs::write(&rc_path, rc_source(&ico_path)).unwrap();
    let res_path = out.join("screench.res");

    let rc = std::env::var("RC").unwrap_or_else(|_| "llvm-rc".into());
    match Command::new(&rc)
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
    {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(s) => println!("cargo:warning={rc} failed ({s}); building without the app icon"),
        Err(e) => println!("cargo:warning={rc} not found ({e}); building without the app icon"),
    }
}
