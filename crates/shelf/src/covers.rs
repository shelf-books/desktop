// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::folders::Folders;
use anyhow::{Context, Result, ensure};
use gpui::{DevicePixels, RenderImage, Size, SvgRenderer, SvgSize, size};
use heifer::{Options, image_crate::HeifDecoder};
use image::{
    DynamicImage, Frame, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType,
};
use library::{Catalogue, Cover, Found, Library};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

/// How high a cover is if it is one wide.
pub const RATIO: f32 = 1.5;

/// Enough for a screen that shows two pixels for one.
const KEPT_WIDTH: u32 = 336;
const MAX_PIXELS: u64 = 50_000_000;

/// Finds covers and keeps small versions of them on disk.
pub struct Covers {
    /// Not the one of the window, so looking for files does not hold up changes.
    library: Mutex<Library>,
    /// Only asked while `is_online`, which can change at any time.
    catalogue: Catalogue,
    is_online: Arc<AtomicBool>,
    kept: PathBuf,
}

impl Covers {
    pub fn open(folders: &Folders, is_online: Arc<AtomicBool>) -> Result<Covers> {
        let kept = folders.cache.join("covers");
        fs::create_dir_all(&kept)?;
        Ok(Covers {
            library: Mutex::new(folders.open()?),
            catalogue: Catalogue::new(folders.cache.join("answers")),
            is_online,
            kept,
        })
    }

    /// See `Catalogue::find`.
    pub fn find_book(&self, isbn: &str, title: &str, author: &str) -> Option<Found> {
        let is_online = self.is_online.load(Relaxed);
        is_online.then(|| self.catalogue.find(isbn, title, author))?
    }

    /// The cover of a book, `width` pixels wide.
    pub fn load(&self, item: &str, width: f32) -> Result<Arc<RenderImage>> {
        let path = self.kept.join(self.name(item)?);
        let kept = fs::read(&path).ok().and_then(|bytes| decode(&bytes).ok());
        let cover = match kept {
            Some(cover) => cover,
            None => {
                let cover = self.find(item)?;
                let file = fs::File::create(&path)?;
                cover.write_with_encoder(JpegEncoder::new_with_quality(file, 90))?;
                cover
            }
        };

        let [width, height] = [width, width * RATIO].map(|side| side.ceil() as u32);
        Ok(rendered(cover.resize_to_fill(
            width,
            height,
            FilterType::Triangle,
        )))
    }

    /// Another one as soon as the book has another cover.
    fn name(&self, item: &str) -> Result<String> {
        let library = self.lock();
        let book = library.store.item(item)?;
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        for name in ["cover", "coverUrl", "file", "language"] {
            let value = book.get(name).and_then(|value| value.as_str());
            value.hash(&mut hasher);
        }
        // Until a chosen picture arrives from another device, a different one is shown.
        if let Some(cover) = book.get("cover").and_then(|value| value.as_str()) {
            let is_here = library.picture_folder().join(cover).is_file();
            is_here.hash(&mut hasher);
        }
        Ok(format!("{:016x}.jpg", hasher.finish()))
    }

    fn find(&self, item: &str) -> Result<DynamicImage> {
        let covers = self.lock().covers(item)?;
        let cover = covers
            .iter()
            .filter(|cover| self.may_load(cover))
            .find_map(|cover| decode(&cover.load(&self.catalogue).ok()?).ok())
            .context("no cover")?;
        let is_large = cover.width() > KEPT_WIDTH;
        let cover = match is_large {
            true => cover.thumbnail(KEPT_WIDTH, 4 * KEPT_WIDTH),
            false => cover,
        };
        Ok(cover.into_rgb8().into())
    }

    fn may_load(&self, cover: &Cover) -> bool {
        self.is_online.load(Relaxed) || !matches!(cover, Cover::Online(_))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Library> {
        self.library
            .lock()
            .expect("no thread panics while it reads")
    }
}

pub fn rendered(picture: DynamicImage) -> Arc<RenderImage> {
    let mut pixels = picture.into_rgba8();
    for pixel in pixels.pixels_mut() {
        // GPUI wants blue first.
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

/// How large a picture in a book is.
pub fn natural_size(bytes: &[u8], svg: &SvgRenderer) -> Result<Size<f32>> {
    let (width, height) = if is_svg(bytes) {
        let Size { width, height } = svg.parse_svg(bytes)?.intrinsic_size();
        (width, height)
    } else if is_heif(bytes) {
        let picture = decode(bytes)?;
        (picture.width() as f32, picture.height() as f32)
    } else {
        let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        let (width, height) = reader.into_dimensions()?;
        (width as f32, height as f32)
    };
    ensure!(width >= 1.0 && height >= 1.0, "The picture is empty");
    Ok(size(width, height))
}

/// A picture in a book, in the size it is shown.
pub fn picture(
    bytes: &[u8],
    size: Size<DevicePixels>,
    svg: &SvgRenderer,
) -> Result<Arc<RenderImage>> {
    if is_svg(bytes) {
        return Ok(svg.render_parsed(&svg.parse_svg(bytes)?, SvgSize::ExactSize(size))?);
    }
    let [width, height] = [size.width, size.height].map(|side| i32::from(side) as u32);
    let picture = decode(bytes)?;
    Ok(rendered(picture.resize_exact(
        width,
        height,
        FilterType::Triangle,
    )))
}

fn is_svg(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(1024)];
    String::from_utf8_lossy(start).contains("<svg")
}

fn is_heif(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp")
}

fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    if is_heif(bytes) {
        let options = Options::new()
            .with_max_threads(1)
            .with_max_pixels(MAX_PIXELS);
        let decoder = HeifDecoder::from_bytes(bytes, &options)?;
        return Ok(DynamicImage::from_decoder(decoder)?);
    }

    let reader = || ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let (width, height) = reader()?.into_dimensions()?;
    let pixels = u64::from(width) * u64::from(height);
    ensure!(pixels <= MAX_PIXELS, "The picture is too large");
    Ok(reader()?.decode()?)
}
