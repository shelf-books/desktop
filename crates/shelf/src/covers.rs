// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::folders::Folders;
use anyhow::{Context, Result, ensure};
use gpui::RenderImage;
use heifer::{Options, image_crate::HeifDecoder};
use image::{
    DynamicImage, Frame, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType,
};
use library::{Catalogue, Library};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
    path::PathBuf,
    sync::{Arc, Mutex},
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
    pub catalogue: Catalogue,
    kept: PathBuf,
}

impl Covers {
    pub fn open(folders: &Folders) -> Result<Covers> {
        let kept = folders.cache.join("covers");
        fs::create_dir_all(&kept)?;
        Ok(Covers {
            library: Mutex::new(folders.open()?),
            catalogue: Catalogue::new(folders.cache.join("answers")),
            kept,
        })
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
        let cover = cover.resize_to_fill(width, height, FilterType::Triangle);
        let mut pixels = cover.into_rgba8();
        for pixel in pixels.pixels_mut() {
            // GPUI wants blue first.
            pixel.0.swap(0, 2);
        }
        Ok(Arc::new(RenderImage::new([Frame::new(pixels)])))
    }

    /// Another one as soon as the book has another cover.
    fn name(&self, item: &str) -> Result<String> {
        let book = self.lock().store.item(item)?;
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        for name in ["cover", "coverUrl", "file", "language"] {
            let value = book.get(name).and_then(|value| value.as_str());
            value.hash(&mut hasher);
        }
        Ok(format!("{:016x}.jpg", hasher.finish()))
    }

    fn find(&self, item: &str) -> Result<DynamicImage> {
        let covers = self.lock().covers(item)?;
        let cover = covers
            .iter()
            .find_map(|cover| decode(&cover.load(&self.catalogue).ok()?).ok())
            .context("no cover")?;
        let is_large = cover.width() > KEPT_WIDTH;
        let cover = match is_large {
            true => cover.thumbnail(KEPT_WIDTH, 4 * KEPT_WIDTH),
            false => cover,
        };
        Ok(cover.into_rgb8().into())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Library> {
        self.library
            .lock()
            .expect("no thread panics while it reads")
    }
}

fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    if bytes.get(4..8) == Some(b"ftyp") {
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
