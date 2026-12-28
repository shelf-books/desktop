// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::folders::Folders;
use anyhow::{Context, Result, ensure};
use gpui::{DevicePixels, RenderImage, Size, SvgRenderer, SvgSize, size};
use heifer::{Options, image_crate::HeifDecoder};
use image::{
    DynamicImage, Frame, ImageFormat, ImageReader, RgbaImage, codecs::jpeg::JpegEncoder,
    imageops::FilterType,
};
use library::{Catalogue, Cover, Library, NoCover, replace_file};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

/// How high a cover is if it is one wide.
pub const RATIO: f32 = 1.5;

/// Enough for a screen that shows two pixels for one.
const KEPT_WIDTH: u32 = 336;
const MAX_PIXELS: u64 = 50_000_000;
/// Of what is drawn at once, which are 32 MB.
pub const MOST_PIXELS: f32 = 8_000_000.0;
/// What every graphics card can draw.
const LONGEST_SIDE: f32 = 8192.0;

/// Finds covers and keeps small versions of them on disk.
pub struct Covers {
    /// Not the one of the window, so looking for files does not hold up changes.
    library: Mutex<Library>,
    pub catalogue: Catalogue,
    kept: PathBuf,
}

impl Covers {
    pub fn open(folders: &Folders, is_online: Arc<AtomicBool>) -> Result<Covers> {
        let kept = folders.cache.join("covers");
        fs::create_dir_all(&kept)?;
        Ok(Covers {
            library: Mutex::new(folders.open()?),
            catalogue: folders.catalogue(is_online),
            kept,
        })
    }

    /// The cover of a book, `width` pixels wide. See `Library::covers` for `language`.
    pub fn load(
        &self,
        item: &str,
        language: &str,
        width: f32,
    ) -> Result<Arc<RenderImage>> {
        let path = self.kept.join(self.name(item, language)?);
        let kept = fs::read(&path).ok().and_then(|bytes| decode(&bytes).ok());
        let cover = match kept {
            Some(cover) => {
                // It can have had another file since, for example before `undo`.
                _ = self.lock().note_cover(item, true);
                cover
            }
            None => {
                let cover = self.find(item, language)?;
                let mut bytes = Vec::new();
                let encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
                cover.write_with_encoder(encoder)?;
                // Another thread can read it meanwhile.
                replace_file(&path, &bytes)?;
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
    fn name(&self, item: &str, language: &str) -> Result<String> {
        let library = self.lock();
        let book = library.store.item(item)?;
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        for name in ["cover", "coverUrl", "file", "language"] {
            let value = book.get(name).and_then(|value| value.as_str());
            let other = (name == "language" && !language.is_empty()).then_some(language);
            let value = value.or(other);
            value.hash(&mut hasher);
        }
        // Until a chosen picture arrives from another device, a different one is shown.
        if let Some(cover) = book.get("cover").and_then(|value| value.as_str()) {
            let is_here = library.picture_folder().join(cover).is_file();
            is_here.hash(&mut hasher);
        }
        Ok(format!("{:016x}.jpg", hasher.finish()))
    }

    fn find(&self, item: &str, language: &str) -> Result<DynamicImage> {
        let covers = self.lock().covers(item, language)?;
        // Not if it only could not be loaded.
        let mut has_none = true;
        let load = |cover: &Cover| match cover.load(&self.catalogue) {
            Ok(picture) => {
                let picture = decode(&picture).ok();
                has_none &= picture.is_some();
                picture
            }
            Err(error) => {
                has_none &= error.is::<NoCover>();
                None
            }
        };
        let cover = covers.iter().find_map(load);
        if cover.is_some() || has_none {
            self.lock().note_cover(item, cover.is_some())?;
        }
        let cover = cover.context("no cover")?;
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

pub fn rendered(picture: DynamicImage) -> Arc<RenderImage> {
    let mut pixels = picture.into_rgba8();
    swap_red_and_blue(&mut pixels);
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

/// GPUI wants blue first.
pub fn swap_red_and_blue(pixels: &mut RgbaImage) {
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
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

/// The same shape, but not more than can be drawn.
pub fn limited(size: Size<f32>) -> Size<DevicePixels> {
    let scale = (MOST_PIXELS / (size.width * size.height)).sqrt();
    let scale = scale.min(LONGEST_SIDE / size.width.max(size.height));
    size.map(|side| DevicePixels((side * scale.min(1.0)).round().max(1.0) as i32))
}

/// Still with blue first.
pub fn pixels(picture: &RenderImage) -> Result<RgbaImage> {
    let size = picture.size(0).map(|side| i32::from(side) as u32);
    let pixels = picture.as_bytes(0).context("no picture")?.to_vec();
    RgbaImage::from_raw(size.width, size.height, pixels).context("wrong size")
}

pub fn png(bytes: &[u8], svg: &SvgRenderer) -> Result<Vec<u8>> {
    let picture = picture(bytes, limited(natural_size(bytes, svg)?), svg)?;
    let mut pixels = pixels(&picture)?;
    swap_red_and_blue(&mut pixels);
    let mut file = Cursor::new(Vec::new());
    pixels.write_to(&mut file, ImageFormat::Png)?;
    Ok(file.into_inner())
}

/// The ending of a file with this picture.
pub fn ending(bytes: &[u8]) -> Result<&'static str> {
    if is_svg(bytes) {
        return Ok("svg");
    }
    if is_heif(bytes) {
        return Ok("avif");
    }
    let format = image::guess_format(bytes)?;
    Ok(format.extensions_str().first().context("no ending")?)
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
