//! Photo processing: every image is decoded and encoded again, which removes
//! EXIF, GPS and anything hidden in the file. The original is never stored.
//!
//! Faces and number plates are not detected automatically: the moderator must
//! hide them with the `blur` rectangles, or reject the photo.

use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Result, anyhow, ensure};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use serde::Deserialize;

pub const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;
const MAX_SIDE: u32 = 8_000;
const MIN_SIDE: u32 = 320;
/// Once decoded. The limits of the library do not cover the final buffer.
const MAX_DECODE_BYTES: u64 = 64_000_000;
pub const SIZES: [u32; 2] = [1_280, 320];
const QUALITY: f32 = 78.0;

/// Rectangle to hide, as fractions of the image.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub fn is_valid(&self) -> bool {
        let values = [self.x, self.y, self.width, self.height];
        values.iter().all(|v| (0.0..=1.0).contains(v)) && self.width > 0.0 && self.height > 0.0
    }
}

/// Decodes an untrusted file within strict limits. The type comes from the
/// content, never from what the client says.
pub fn decode_upload(bytes: &[u8]) -> Result<DynamicImage> {
    ensure!(bytes.len() <= MAX_UPLOAD_BYTES, "file too large");
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)),
        "unsupported image type"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(u64::from(width) * u64::from(height) <= MAX_PIXELS, "too many pixels");
    ensure!(width.min(height) >= MIN_SIDE, "image too small");
    ensure!(decoder.total_bytes() <= MAX_DECODE_BYTES, "too large once decoded");
    // The rotation lives in the metadata, so it is applied before losing them.
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    // Smaller first: turning and filtering need a second copy.
    let enough = SIZES[0] * 2;
    if image.width().max(image.height()) > enough {
        image = image.thumbnail(enough, enough);
    }
    image.apply_orientation(orientation);
    Ok(image)
}

fn encode(image: &DynamicImage) -> Result<Vec<u8>> {
    let rgb = image.to_rgb8();
    let encoder = webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height());
    Ok(encoder.encode(QUALITY).to_vec())
}

fn file(dir: &Path, id: &str, size: u32) -> PathBuf {
    dir.join(format!("{id}-{size}.webp"))
}

/// Path of a stored image. Ids come from our own database.
pub fn path(dir: &Path, id: &str, size: u32) -> PathBuf {
    file(dir, id, size)
}

fn store(image: &DynamicImage, dir: &Path, id: &str) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    for size in SIZES {
        // Never enlarge.
        let resized = if image.width().max(image.height()) > size {
            image.resize(size, size, FilterType::Triangle)
        } else {
            image.clone()
        };
        let target = file(dir, id, size);
        let temporary = target.with_extension("tmp");
        std::fs::write(&temporary, encode(&resized)?)?;
        std::fs::rename(temporary, target)?;
    }
    Ok(())
}

/// Checks, converts and stores an upload. Blocking and costly.
pub fn save_upload(bytes: &[u8], dir: &Path, id: &str) -> Result<()> {
    store(&decode_upload(bytes)?, dir, id)
}

/// Hides areas for good: the stored files are replaced.
pub fn hide_areas(dir: &Path, id: &str, areas: &[Area]) -> Result<()> {
    let bytes = std::fs::read(file(dir, id, SIZES[0]))?;
    let mut image = image::load_from_memory_with_format(&bytes, ImageFormat::WebP)
        .map_err(|e| anyhow!("stored image unreadable: {e}"))?
        .to_rgb8();
    let (width, height) = (f64::from(image.width()), f64::from(image.height()));
    for area in areas {
        let x = ((area.x * width) as u32).min(image.width() - 1);
        let y = ((area.y * height) as u32).min(image.height() - 1);
        let w = ((area.width * width).ceil() as u32).clamp(1, image.width() - x);
        let h = ((area.height * height).ceil() as u32).clamp(1, image.height() - y);
        // Large flat tiles, not a soft blur: a blur can sometimes be undone.
        let part = image::imageops::crop_imm(&image, x, y, w, h).to_image();
        let tiles = image::imageops::resize(
            &part,
            w.div_ceil(48).max(2),
            h.div_ceil(48).max(2),
            FilterType::Triangle,
        );
        let hidden = image::imageops::resize(&tiles, w, h, FilterType::Nearest);
        image::imageops::replace(&mut image, &hidden, i64::from(x), i64::from(y));
    }
    store(&DynamicImage::ImageRgb8(image), dir, id)
}

pub fn delete_files(dir: &Path, id: &str) {
    for size in SIZES {
        let path = file(dir, id, size);
        let _ = std::fs::remove_file(path.with_extension("tmp"));
        let _ = std::fs::remove_file(path);
    }
}

/// Photos that have files but are not in `known`. Recent files are left alone:
/// an upload writes them before its row.
pub fn orphans(dir: &Path, known: &HashSet<String>, before: SystemTime) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<String> = entries
        .flatten()
        .filter(|e| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < before))
        .filter_map(|e| Some(e.file_name().to_str()?.rsplit_once('-')?.0.to_owned()))
        .filter(|id| !known.contains(id))
        .collect();
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_without_a_row_are_found() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["kept", "lost"] {
            std::fs::write(file(dir.path(), id, SIZES[0]), "x").unwrap();
            std::fs::write(file(dir.path(), id, SIZES[1]), "x").unwrap();
        }
        let known = HashSet::from(["kept".to_owned()]);
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        assert_eq!(orphans(dir.path(), &known, later), ["lost"]);
        let before = SystemTime::now() - std::time::Duration::from_secs(5);
        assert!(orphans(dir.path(), &known, before).is_empty(), "perhaps an upload");
    }
    use image::{Rgb, RgbImage};

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let image = RgbImage::from_fn(width, height, |x, y| {
            Rgb([
                (x * 255 / width) as u8,
                (y * 255 / height) as u8,
                ((x / 8 + y / 8) % 2 * 255) as u8,
            ])
        });
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    /// Adds an EXIF block with orientation 6 (rotate 90 degrees) and a marker.
    fn with_exif(jpeg: &[u8]) -> Vec<u8> {
        let mut tiff = b"MM\0*\0\0\0\x08\0\x02".to_vec();
        tiff.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0"); // Orientation = 6
        tiff.extend(b"\x01\x0f\0\x02\0\0\0\x0c\0\0\0\x26"); // Make, at offset 38
        tiff.extend(b"\0\0\0\0SECRET-PLACE");
        let mut out = jpeg[..2].to_vec();
        out.extend([0xff, 0xe1]);
        out.extend((tiff.len() as u16 + 8).to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(tiff);
        out.extend(&jpeg[2..]);
        out
    }

    #[test]
    fn metadata_is_gone_but_the_rotation_is_applied() {
        let dir = tempfile::tempdir().unwrap();
        let upload = with_exif(&jpeg(1600, 800));
        assert!(upload.windows(6).any(|w| w == b"SECRET"));
        save_upload(&upload, dir.path(), "p").unwrap();
        for (size, expected) in [(1_280, (640, 1_280)), (320, (160, 320))] {
            let stored = std::fs::read(path(dir.path(), "p", size)).unwrap();
            assert!(!stored.windows(6).any(|w| w == b"SECRET"));
            assert!(!stored.windows(4).any(|w| w == b"EXIF" || w == b"Exif"));
            let image = image::load_from_memory(&stored).unwrap();
            assert_eq!((image.width(), image.height()), expected);
        }
        delete_files(dir.path(), "p");
        assert!(!path(dir.path(), "p", 320).exists());
    }

    #[test]
    fn hostile_files_are_refused() {
        assert!(decode_upload(b"<svg onload=alert(1)>").is_err());
        assert!(decode_upload(b"GIF89a\x01\0\x01\0").is_err());
        assert!(decode_upload(&jpeg(100, 100)).is_err(), "too small");
        assert!(decode_upload(&vec![0; MAX_UPLOAD_BYTES + 1]).is_err());
        // A PNG header that announces 60 000 x 60 000 pixels.
        let mut bomb =
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\xea\x60\0\0\xea\x60\x08\x02\0\0\0".to_vec();
        bomb.extend([0; 32]);
        assert!(decode_upload(&bomb).is_err());
    }

    #[test]
    fn hidden_areas_lose_their_details() {
        let dir = tempfile::tempdir().unwrap();
        save_upload(&jpeg(1_280, 960), dir.path(), "p").unwrap();
        let read = || {
            let bytes = std::fs::read(path(dir.path(), "p", 1_280)).unwrap();
            image::load_from_memory(&bytes).unwrap().to_rgb8()
        };
        // Contrast of the checkerboard in the blue channel.
        let contrast = |image: &RgbImage, x0: u32| {
            let values = (x0..x0 + 32).map(|x| image.get_pixel(x, 100)[2]);
            values.clone().max().unwrap() - values.min().unwrap()
        };
        assert!(contrast(&read(), 100) > 150);
        hide_areas(dir.path(), "p", &[Area { x: 0.05, y: 0.05, width: 0.2, height: 0.2 }]).unwrap();
        let image = read();
        assert!(contrast(&image, 100) < 60);
        assert!(contrast(&image, 800) > 150, "the rest is untouched");
    }
}
