//! Background worker: PNG encoding, saving and clipboard, kept off the
//! hotkey thread so the next keypress is never delayed. Telegram uploads
//! are handed on to their own thread (see `upload`).

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};

use crate::config::{self, TelegramTarget};
use crate::upload::{Job, Uploader};
use crate::win::capture::Image;
use crate::win::clipboard;

pub struct Shot {
    pub image: Image,
    pub taken: DateTime<Local>,
    pub output: config::Output,
    /// Set when Telegram output is on.
    pub telegram: Option<TelegramTarget>,
}

pub struct Worker {
    tx: Option<Sender<Shot>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn() -> Worker {
        let (tx, rx) = channel();
        let thread = std::thread::Builder::new()
            .name("output".into())
            .spawn(move || run(rx))
            .expect("spawning output thread");
        Worker {
            tx: Some(tx),
            thread: Some(thread),
        }
    }

    pub fn submit(&self, shot: Shot) {
        if let Some(tx) = &self.tx
            && tx.send(shot).is_err()
        {
            tracing::error!("output thread is gone; shot dropped");
        }
    }
}

impl Drop for Worker {
    /// Finish pending shots before exit.
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Name for the file in Telegram: the saved file's name, or the name it
/// would have had.
fn upload_name(shot: &Shot, saved: Option<&Path>) -> String {
    saved
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| {
            shot.output
                .file_stem(&shot.taken)
                .ok()
                .map(|s| format!("{s}.png"))
        })
        .unwrap_or_else(|| "screenshot.png".into())
}

fn run(rx: Receiver<Shot>) {
    // Started lazily: most setups never use it.
    let mut uploader: Option<Uploader> = None;
    for shot in rx {
        let started = Instant::now();
        let png = match encode_png(&shot.image) {
            Ok(png) => Arc::new(png),
            Err(e) => {
                tracing::error!("encoding PNG failed: {e:#}");
                continue;
            }
        };
        let mut saved = None;
        if shot.output.file {
            match save(&shot, &png) {
                Ok(path) => {
                    tracing::info!("saved {}", path.display());
                    saved = Some(path);
                }
                Err(e) => tracing::error!("saving shot failed: {e:#}"),
            }
        }
        if shot.output.clipboard {
            match clipboard::set_image(&shot.image, &png) {
                Ok(()) => tracing::info!("copied to clipboard"),
                Err(e) => tracing::error!("copying to clipboard failed: {e:#}"),
            }
        }
        if let Some(target) = shot.telegram.clone() {
            let file_name = upload_name(&shot, saved.as_deref());
            uploader.get_or_insert_with(Uploader::spawn).submit(Job {
                png: Arc::clone(&png),
                file_name,
                target,
            });
        }
        tracing::debug!(
            "output for {}x{} done in {} ms ({} KiB PNG)",
            shot.image.width,
            shot.image.height,
            started.elapsed().as_millis(),
            png.len() / 1024
        );
    }
}

/// Screenshots are opaque, so encode as RGB: smaller files than RGBA.
pub fn encode_png(image: &Image) -> Result<Vec<u8>> {
    let mut rgb = Vec::with_capacity(image.width as usize * image.height as usize * 3);
    for px in image.bgra.as_chunks::<4>().0 {
        rgb.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, image.width, image.height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = enc.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(out)
}

fn save(shot: &Shot, png: &[u8]) -> Result<PathBuf> {
    let dir = shot.output.directory()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let stem = shot.output.file_stem(&shot.taken)?;
    write_unique(&dir, &stem, png)
}

/// Write `<stem>.png`, or `<stem>_2.png`, `<stem>_3.png`... never overwriting.
fn write_unique(dir: &Path, stem: &str, data: &[u8]) -> Result<PathBuf> {
    for n in 1u32.. {
        let name = if n == 1 {
            format!("{stem}.png")
        } else {
            format!("{stem}_{n}.png")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(data)
                    .with_context(|| format!("writing {}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("creating {}", path.display())),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trips_pixels() {
        // 2x1 image: one red, one blue pixel (BGRA).
        let image = Image {
            width: 2,
            height: 1,
            bgra: vec![0, 0, 255, 255, 255, 0, 0, 255],
        };
        let png = encode_png(&image).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(&buf[..info.buffer_size()], &[255, 0, 0, 0, 0, 255]);
    }

    #[test]
    fn unique_names_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("screench-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = write_unique(&dir, "shot", b"1").unwrap();
        let b = write_unique(&dir, "shot", b"2").unwrap();
        assert_eq!(a.file_name().unwrap(), "shot.png");
        assert_eq!(b.file_name().unwrap(), "shot_2.png");
        assert_eq!(std::fs::read(&a).unwrap(), b"1");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
