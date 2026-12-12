// SPDX-License-Identifier: GPL-3.0-or-later
//! Downscaled copies of package images for the carousel tiles.
//!
//! A tile is a few hundred pixels wide, while studios ship covers of
//! 2000 × 2000 and more. The webview decodes an image at its full size each
//! time its tile scrolls into view, on the main thread: tens of milliseconds
//! in the middle of the selection animation. `game-asset://…?thumb=<px>` asks
//! for a copy whose short side is `<px>` instead. Copies are made once with
//! gdk-pixbuf (already linked through GTK) and kept in
//! `<appdata>/cache/thumbnails/`, named after the source's path, size and
//! modification time, so a replaced cover gets a new one.
//!
//! Whenever a copy can't or needn't be made (already small, a format
//! gdk-pixbuf has no loader for, an animation) the caller serves the
//! original; an empty cache file remembers that, so the image isn't decoded
//! again at every start.

use gtk::gdk_pixbuf::{InterpType, Pixbuf};
use gtk::{gio, glib};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

/// Bounds of `thumb=<px>`; anything outside is served unscaled.
const MIN_SIZE: u32 = 32;
const MAX_SIZE: u32 = 2048;
const JPEG_QUALITY: &str = "88";

/// One copy is made at a time: a decoded cover is tens of megabytes, and the
/// webview asks for every cover at once while the launcher boots.
static MAKING: Mutex<()> = Mutex::new(());

pub struct Thumbnail {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

/// The `thumb=<px>` parameter of a request's query string, if it is usable.
pub fn requested_size(query: Option<&str>) -> Option<u32> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("thumb="))
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|px| (MIN_SIZE..=MAX_SIZE).contains(px))
}

pub fn cache_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("cache").join("thumbnails")
}

/// The copy of `source` (whose bytes are `content`) with a short side of
/// `size` pixels, from the cache or made now. `None`: serve the original.
pub fn get(
    cache_dir: &Path,
    source: &Path,
    meta: &std::fs::Metadata,
    content: &[u8],
    size: u32,
) -> Option<Thumbnail> {
    if !is_scalable(source) {
        return None;
    }
    let cached = cache_dir.join(cache_key(source, meta, size));
    if let Some(found) = read_cached(&cached) {
        return found;
    }
    let _one_at_a_time = crate::util::lock_or_recover(&MAKING);
    if let Some(found) = read_cached(&cached) {
        return found;
    }
    let made = scale(content, size);
    if made.is_none() {
        log::debug!("thumbnail: serving {:?} as it is", source);
    }
    let bytes = made.as_ref().map(|t| t.bytes.as_slice()).unwrap_or(&[]);
    if let Err(e) = write_atomic(&cached, bytes) {
        log::warn!("thumbnail: could not cache {:?}: {}", cached, e);
    }
    made
}

/// Formats worth scaling. A GIF may be animated and an SVG has no pixels.
fn is_scalable(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp")
    )
}

fn cache_key(source: &Path, meta: &std::fs::Metadata, size: u32) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hash = Sha256::new();
    hash.update(source.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(format!("{}:{}:{}", meta.len(), modified, size));
    hash.finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `None`: nothing cached. `Some(None)`: cached decision to serve the original.
fn read_cached(path: &Path) -> Option<Option<Thumbnail>> {
    let bytes = std::fs::read(path).ok()?;
    Some(mime_of(&bytes).map(|mime| Thumbnail { bytes, mime }))
}

fn mime_of(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG") {
        Some("image/png")
    } else {
        None
    }
}

fn scale(content: &[u8], size: u32) -> Option<Thumbnail> {
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(content));
    let decoded = Pixbuf::from_stream(&stream, gio::Cancellable::NONE).ok()?;
    // The webview turns a photo the way its EXIF data says; so must the copy.
    let image = decoded.apply_embedded_orientation().unwrap_or(decoded);
    let (width, height) = (image.width(), image.height());
    let short = width.min(height);
    let size = i32::try_from(size).ok()?;
    if short <= size {
        return None;
    }
    let scaled = image.scale_simple(
        (i64::from(width) * i64::from(size) / i64::from(short)) as i32,
        (i64::from(height) * i64::from(size) / i64::from(short)) as i32,
        InterpType::Bilinear,
    )?;
    let (format, mime, options): (&str, &'static str, &[(&str, &str)]) = if scaled.has_alpha() {
        ("png", "image/png", &[])
    } else {
        ("jpeg", "image/jpeg", &[("quality", JPEG_QUALITY)])
    };
    let bytes = scaled.save_to_bufferv(format, options).ok()?;
    Some(Thumbnail { bytes, mime })
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk_pixbuf::Colorspace;
    use tempfile::TempDir;

    fn picture(width: i32, height: i32, alpha: bool, format: &str) -> Vec<u8> {
        let pixbuf = Pixbuf::new(Colorspace::Rgb, alpha, 8, width, height).unwrap();
        pixbuf.fill(0x3366_99ff);
        pixbuf.save_to_bufferv(format, &[]).unwrap()
    }

    fn dimensions(bytes: &[u8]) -> (i32, i32) {
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(bytes));
        let pixbuf = Pixbuf::from_stream(&stream, gio::Cancellable::NONE).unwrap();
        (pixbuf.width(), pixbuf.height())
    }

    fn source(dir: &TempDir, name: &str, bytes: &[u8]) -> (PathBuf, std::fs::Metadata) {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        (path, meta)
    }

    #[test]
    fn requested_size_reads_thumb_and_refuses_silly_values() {
        assert_eq!(requested_size(Some("thumb=512")), Some(512));
        assert_eq!(requested_size(Some("v=2&thumb=256")), Some(256));
        assert_eq!(requested_size(None), None);
        assert_eq!(requested_size(Some("")), None);
        assert_eq!(requested_size(Some("thumb=")), None);
        assert_eq!(requested_size(Some("thumb=abc")), None);
        assert_eq!(requested_size(Some("thumb=8")), None);
        assert_eq!(requested_size(Some("thumb=100000")), None);
        assert_eq!(requested_size(Some("xthumb=512")), None);
    }

    #[test]
    fn scales_the_short_side_and_keeps_the_aspect_ratio() {
        let dir = TempDir::new().unwrap();
        let cache = dir.path().join("cache");
        let bytes = picture(1200, 1800, false, "jpeg");
        let (path, meta) = source(&dir, "cover.jpg", &bytes);

        let thumb = get(&cache, &path, &meta, &bytes, 300).expect("a thumbnail");
        assert_eq!(thumb.mime, "image/jpeg");
        assert_eq!(dimensions(&thumb.bytes), (300, 450));
        assert!(thumb.bytes.len() < bytes.len());
    }

    #[test]
    fn keeps_transparency_as_png() {
        let dir = TempDir::new().unwrap();
        let bytes = picture(900, 900, true, "png");
        let (path, meta) = source(&dir, "cover.png", &bytes);

        let thumb = get(&dir.path().join("cache"), &path, &meta, &bytes, 128).unwrap();
        assert_eq!(thumb.mime, "image/png");
        assert_eq!(dimensions(&thumb.bytes), (128, 128));
    }

    #[test]
    fn serves_from_the_cache_without_decoding_again() {
        let dir = TempDir::new().unwrap();
        let cache = dir.path().join("cache");
        let bytes = picture(800, 800, false, "jpeg");
        let (path, meta) = source(&dir, "cover.jpg", &bytes);

        let first = get(&cache, &path, &meta, &bytes, 200).unwrap();
        // Garbage instead of the picture: only the cache can answer.
        let second = get(&cache, &path, &meta, b"not an image", 200).unwrap();
        assert_eq!(first.bytes, second.bytes);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
    }

    #[test]
    fn a_replaced_source_gets_a_new_thumbnail() {
        let dir = TempDir::new().unwrap();
        let cache = dir.path().join("cache");
        let bytes = picture(800, 800, false, "jpeg");
        let (path, meta) = source(&dir, "cover.jpg", &bytes);
        get(&cache, &path, &meta, &bytes, 200).unwrap();

        let bigger = picture(1000, 2000, false, "jpeg");
        let (path, meta) = source(&dir, "cover.jpg", &bigger);
        let thumb = get(&cache, &path, &meta, &bigger, 200).unwrap();
        assert_eq!(dimensions(&thumb.bytes), (200, 400));
    }

    #[test]
    fn a_small_picture_is_served_as_it_is_and_that_is_remembered() {
        let dir = TempDir::new().unwrap();
        let cache = dir.path().join("cache");
        let bytes = picture(400, 300, false, "jpeg");
        let (path, meta) = source(&dir, "cover.jpg", &bytes);

        assert!(get(&cache, &path, &meta, &bytes, 512).is_none());
        let marker = std::fs::read_dir(&cache).unwrap().next().unwrap().unwrap();
        assert_eq!(marker.metadata().unwrap().len(), 0);
        assert!(get(&cache, &path, &meta, &bytes, 512).is_none());
    }

    #[test]
    fn undecodable_and_unscalable_files_are_served_as_they_are() {
        let dir = TempDir::new().unwrap();
        let cache = dir.path().join("cache");
        let (path, meta) = source(&dir, "cover.jpg", b"not an image");
        assert!(get(&cache, &path, &meta, b"not an image", 512).is_none());

        let gif = picture(900, 900, false, "png");
        let (path, meta) = source(&dir, "cover.gif", &gif);
        assert!(get(&cache, &path, &meta, &gif, 128).is_none());
        let (path, meta) = source(&dir, "logo.svg", b"<svg/>");
        assert!(get(&cache, &path, &meta, b"<svg/>", 128).is_none());
    }
}
