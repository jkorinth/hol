// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Item images.
//!
//! Uploads are never stored as sent. They are decoded with strict limits,
//! oriented, scaled down and re-encoded as JPEG. This drops all metadata
//! (EXIF, GPS position, camera serial numbers) and anything else a crafted
//! file could carry.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use hol_core::ImageId;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage};
use serde::{Deserialize, Serialize};

/// Largest accepted upload.
pub const MAX_UPLOAD: usize = 15 * 1024 * 1024;
/// Largest accepted image dimension, before scaling.
const MAX_INPUT_DIM: u32 = 12_000;
/// Memory the decoder may allocate.
const MAX_ALLOC: u64 = 512 * 1024 * 1024;
/// Stored images fit into this square.
pub const MAX_DIM: u32 = 1024;
const JPEG_QUALITY: u8 = 85;

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("unsupported image format, use JPEG, PNG or WebP")]
    Unsupported,
    #[error("image could not be read")]
    Invalid,
    #[error("image is too large")]
    TooLarge,
    #[error("storage error")]
    Io(#[from] std::io::Error),
}

/// Decoding may take up to [`MAX_ALLOC`]; one at a time keeps that within
/// the server's memory.
static DECODING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn decoding() -> std::sync::MutexGuard<'static, ()> {
    DECODING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Size of search result thumbnails.
pub const THUMB_DIM: u32 = 256;

/// Validates, cleans and re-encodes an uploaded image. CPU-heavy: call from
/// a blocking task.
pub fn process(bytes: &[u8]) -> Result<Vec<u8>, ImageError> {
    process_to(bytes, MAX_DIM)
}

/// Like [`process`], fitting the result into `max_dim` × `max_dim`.
pub fn process_to(bytes: &[u8], max_dim: u32) -> Result<Vec<u8>, ImageError> {
    let _decoding = decoding();
    let img = decode(
        bytes,
        &[ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP],
    )?;
    let img = fit(img, max_dim);
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&flatten(&img))
        .map_err(|_| ImageError::Invalid)?;
    Ok(out)
}

/// Size of source icons.
pub const ICON_DIM: u32 = 32;

/// Re-encodes a site icon (ICO, PNG, …) as a small PNG, keeping
/// transparency.
pub fn icon(bytes: &[u8]) -> Result<Vec<u8>, ImageError> {
    if bytes.len() > 256 * 1024 {
        return Err(ImageError::TooLarge);
    }
    let _decoding = decoding();
    let img = decode(
        bytes,
        &[
            ImageFormat::Ico,
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::WebP,
        ],
    )?;
    let img = fit(img, ICON_DIM).into_rgba8();
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|_| ImageError::Invalid)?;
    Ok(out)
}

fn fit(img: DynamicImage, max_dim: u32) -> DynamicImage {
    if img.width() > max_dim || img.height() > max_dim {
        img.resize(max_dim, max_dim, image::imageops::FilterType::Lanczos3)
    } else {
        img
    }
}

/// Decodes one of `formats` with strict limits, applying the orientation.
fn decode(bytes: &[u8], formats: &[ImageFormat]) -> Result<DynamicImage, ImageError> {
    if bytes.len() > MAX_UPLOAD {
        return Err(ImageError::TooLarge);
    }
    // The format comes from the content, never from a client-provided type.
    let format = image::guess_format(bytes).map_err(|_| ImageError::Unsupported)?;
    if !formats.contains(&format) {
        return Err(ImageError::Unsupported);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_INPUT_DIM);
    limits.max_image_height = Some(MAX_INPUT_DIM);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);

    let mut decoder = reader.into_decoder().map_err(|e| match e {
        image::ImageError::Limits(_) => ImageError::TooLarge,
        _ => ImageError::Invalid,
    })?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| match e {
        image::ImageError::Limits(_) => ImageError::TooLarge,
        _ => ImageError::Invalid,
    })?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img)
}

/// Drops transparency by blending onto white, so transparent areas do not
/// turn black in JPEG.
fn flatten(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = u16::from(p[3]);
        let blend = |c: u8| {
            // Exact in u16: at most 255 * 255 + 255 * 255.
            let v = (u16::from(c) * a + 255 * (255 - a)) / 255;
            u8::try_from(v).unwrap_or(u8::MAX)
        };
        image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])])
    })
}

/// Where an imported image comes from, for attribution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// E.g. "Open Food Facts" or "Wikimedia Commons".
    pub source: String,
    /// The attribution the license requires, as the author asks for it.
    pub author: Option<String>,
    pub license: Option<String>,
    #[serde(default)]
    pub license_url: Option<String>,
    /// Page describing the original.
    pub url: Option<String>,
    /// Rights other than copyright, e.g. `trademarked`.
    #[serde(default)]
    pub restrictions: Vec<String>,
}

impl Source {
    /// Drops links that are not http(s): they come from upstream metadata
    /// anyone can edit, and clients turn them into links.
    fn web_links(mut self) -> Self {
        let web = |u: &Option<String>| {
            u.as_deref()
                .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
        };
        if !web(&self.url) {
            self.url = None;
        }
        if !web(&self.license_url) {
            self.license_url = None;
        }
        self
    }
}

async fn write_atomic(path: &Path, data: Vec<u8>) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, data).await?;
    tokio::fs::rename(&tmp, path).await
}

/// Image files on disk, one JPEG per [`ImageId`], plus a JSON file with the
/// [`Source`] for imported images.
#[derive(Clone, Debug)]
pub struct Images {
    dir: PathBuf,
}

impl Images {
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    fn path(&self, id: ImageId) -> PathBuf {
        // The ID is a UUID, so the file name cannot escape the directory.
        self.dir.join(format!("{id}.jpg"))
    }

    /// Processes and stores an upload, returning its new ID.
    pub async fn store(&self, bytes: bytes::Bytes) -> Result<ImageId, ImageError> {
        self.store_with_source(bytes, None).await
    }

    /// Like [`Images::store`], recording where the image comes from.
    pub async fn store_with_source(
        &self,
        bytes: bytes::Bytes,
        source: Option<Source>,
    ) -> Result<ImageId, ImageError> {
        let jpeg = tokio::task::spawn_blocking(move || process(&bytes))
            .await
            .map_err(|_| ImageError::Invalid)??;
        let id = ImageId::new();
        let path = self.path(id);
        if let Some(source) = source {
            let json = serde_json::to_vec(&source).map_err(|_| ImageError::Invalid)?;
            write_atomic(&path.with_extension("json"), json).await?;
        }
        write_atomic(&path, jpeg).await?;
        Ok(id)
    }

    /// Attribution of an imported image.
    pub async fn source(&self, id: ImageId) -> Result<Option<Source>, ImageError> {
        match tokio::fs::read(self.path(id).with_extension("json")).await {
            Ok(b) => Ok(serde_json::from_slice::<Source>(&b)
                .ok()
                .map(Source::web_links)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The stored JPEG, if it exists.
    pub async fn load(&self, id: ImageId) -> Result<Option<Vec<u8>>, ImageError> {
        match tokio::fs::read(self.path(id)).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgba, RgbaImage};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba([200, 30, 30, 128]));
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    fn jpeg_with_exif() -> Vec<u8> {
        let img = RgbImage::from_pixel(64, 32, image::Rgb([10, 200, 10]));
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg).encode_image(&img).unwrap();
        // Insert an APP1/Exif segment after SOI, as cameras do.
        let payload = b"Exif\0\0GPS 52.52N 13.40E serial 123456";
        let len = u16::try_from(payload.len() + 2).unwrap().to_be_bytes();
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xFF, 0xE1, len[0], len[1]]);
        out.extend_from_slice(payload);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn large_png_becomes_small_jpeg() {
        let out = process(&png(3000, 1500)).unwrap();
        assert_eq!(image::guess_format(&out).unwrap(), ImageFormat::Jpeg);
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (1024, 512));
        // Half-transparent red on white, not on black.
        assert!(img.to_rgb8().get_pixel(10, 10).0[1] > 100);
    }

    #[test]
    fn metadata_is_removed() {
        let input = jpeg_with_exif();
        assert!(contains(&input, b"GPS"));
        let out = process(&input).unwrap();
        assert!(!contains(&out, b"Exif"));
        assert!(!contains(&out, b"GPS"));
    }

    #[test]
    fn rejects_other_formats_and_garbage() {
        assert!(matches!(
            process(b"GIF89a\x01\x00\x01\x00"),
            Err(ImageError::Unsupported)
        ));
        assert!(matches!(
            process(b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
            Err(ImageError::Unsupported)
        ));
        let mut broken = png(10, 10);
        broken.truncate(40);
        assert!(matches!(process(&broken), Err(ImageError::Invalid)));
    }

    #[test]
    fn only_web_links_are_kept() {
        let s = Source {
            source: "Wikimedia Commons".into(),
            author: None,
            license: None,
            license_url: Some("javascript:alert(1)".into()),
            url: Some("https://commons.wikimedia.org/wiki/File:X.jpg".into()),
            restrictions: Vec::new(),
        }
        .web_links();
        assert_eq!(s.license_url, None);
        assert!(s.url.is_some());
    }

    #[test]
    fn rejects_oversized_dimensions() {
        assert!(matches!(
            process(&png(MAX_INPUT_DIM + 1, 1)),
            Err(ImageError::TooLarge)
        ));
    }
}
