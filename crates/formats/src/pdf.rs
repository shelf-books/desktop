// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::pages::{Pages, Source, ensure_size};
use crate::{Book, Content, Protected, decode};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use encoding_rs::WINDOWS_1252;
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::pattern::Pattern;
use hayro::hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, Paint, SoftMask, TransformExt,
    interpret_page,
};
use hayro::hayro_syntax::object::Stream;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::{Affine, BezPath, Point, Rect, Vec2};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::RgbaImage;
use std::collections::HashMap;
use std::mem::take;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::Instant;

/// Some files have other bytes in front.
const LATEST_START: usize = 1024;
/// How a glyph is described: this many units are the size of the font.
const UNITS: f64 = 1000.0;
/// Gaps between words and lines, as a share of the size of the font.
const WORD_GAP: f64 = 0.2;
const LINE_GAP: f64 = 0.5;
/// How much a page may draw, so that a tiny file cannot keep us busy for hours. A step
/// is one glyph, one part of a path or the time all else takes.
const MOST_STEPS: usize = 500_000;
const MICROSECONDS_PER_STEP: usize = 10;
const GROUP_STEPS: usize = 100;
const PIXELS_PER_STEP: usize = 10_000;
/// CMYK and transparency.
const MOST_CHANNELS: u8 = 5;

pub fn is_pdf(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(LATEST_START)];
    start.windows(5).any(|it| it == b"%PDF-")
}

/// Mistakes in the PDF library must not end the program.
fn contain<T>(work: impl FnOnce() -> T) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| anyhow!("The PDF is broken"))
}

pub fn open(bytes: Vec<u8>) -> Result<Book> {
    let pdf = match contain(|| Pdf::new(bytes))? {
        Ok(pdf) => pdf,
        Err(LoadPdfError::Decryption(DecryptionError::InvalidEncryption)) => {
            bail!("The PDF is broken")
        }
        Err(LoadPdfError::Decryption(_)) => bail!(Protected),
        Err(LoadPdfError::Invalid) => bail!("The PDF is broken"),
    };
    ensure!(!pdf.pages().is_empty(), "The PDF has no pages");

    let text = |bytes: &Option<Box<[u8]>>| {
        let text = decode(bytes.as_deref().unwrap_or_default(), |_| WINDOWS_1252);
        text.trim_matches(['\0', ' ', '\n']).to_string()
    };
    let metadata = pdf.metadata();
    Ok(Book {
        title: text(&metadata.title),
        author: text(&metadata.author),
        ..Book::new(Content::Pages(Pages(Source::Pdf(pdf))))
    })
}

fn page(pdf: &Pdf, number: usize) -> Result<&Page<'_>> {
    pdf.pages().get(number).context("No such page")
}

pub fn size(pdf: &Pdf, number: usize) -> Result<(f32, f32)> {
    Ok(page(pdf, number)?.render_dimensions())
}

pub fn render(pdf: &Pdf, number: usize, width: u32) -> Result<RgbaImage> {
    let page = page(pdf, number)?;
    let (own_width, own_height) = page.render_dimensions();
    let height = (own_height * width as f32 / own_width).round().max(1.0);
    let longest = f32::from(u16::MAX);
    ensure!(
        width as f32 <= longest && height <= longest,
        "The page is too large"
    );
    ensure_size(width, height as u32)?;
    look_at(page)?;

    // hayro cuts off fractions of a pixel.
    let settings = PixmapSettings {
        x_scale: (width as f32 + 0.1) / own_width,
        y_scale: (height + 0.1) / own_height,
        bg_color: WHITE,
    };
    let pixels = contain(|| {
        hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &settings,
        )
    })?;
    let (width, height) = (pixels.width().into(), pixels.height().into());
    let bytes = pixels.data_as_u8_slice().to_vec();
    RgbaImage::from_raw(width, height, bytes).context("The page has no pixels")
}

pub fn text(pdf: &Pdf, number: usize) -> Result<String> {
    Ok(look_at(page(pdf, number)?)?.text)
}

/// Goes through a page without decoding its pictures, and fails if one is too large.
fn look_at<'a>(page: &'a Page<'a>) -> Result<Viewer> {
    let mut viewer = Viewer {
        text: String::new(),
        last: None,
        start: Instant::now(),
        steps: 0,
        known: HashMap::new(),
        has_large_picture: false,
    };
    contain(|| {
        let (width, height) = page.render_dimensions();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, width.into(), height.into()),
            &InterpreterCache::new(),
            page.xref(),
            InterpreterSettings::default(),
        );
        interpret_page(page, &mut context, &mut viewer);
    })?;
    ensure!(
        !viewer.has_large_picture,
        "A picture on the page is too large"
    );
    Ok(viewer)
}

fn dimensions(picture: &Stream) -> Option<(u32, u32)> {
    let picture = picture.dict();
    let size = |short, long| picture.get::<u32>(short).or_else(|| picture.get(long));
    size("W", "Width").zip(size("H", "Height"))
}

/// JPEG 2000 and JBIG2 have a size of their own, which can be much larger than the one
/// the PDF states.
fn has_harmless_data(picture: &Stream) -> bool {
    // The PDF library does not export the type of the filters.
    let filters = format!("{:?}", picture.filters());
    let data = picture.raw_data();
    let size = match filters.as_str() {
        "[JpxDecode]" => hayro_jpeg2000::Image::new(&data, &Default::default())
            .ok()
            .filter(|image| image.color_space().num_channels() <= MOST_CHANNELS)
            .map(|image| (image.width(), image.height())),
        "[Jbig2Decode]" => {
            hayro_jbig2::Page::new_embedded(&data, None, &Default::default())
                .ok()
                .map(|page| (page.width(), page.height()))
        }
        _ => return !filters.contains("Jpx") && !filters.contains("Jbig2"),
    };
    size.is_some_and(|(width, height)| ensure_size(width, height).is_ok())
}

struct Viewer {
    text: String,
    /// The end of the last glyph and the size of its font.
    last: Option<(Point, f64)>,
    start: Instant,
    steps: usize,
    /// How many steps the parts seen before took.
    known: HashMap<u128, usize>,
    has_large_picture: bool,
}

impl Viewer {
    fn all_steps(&self) -> usize {
        let time = self.start.elapsed().as_micros() as usize;
        self.steps.saturating_add(time / MICROSECONDS_PER_STEP)
    }

    /// Unwinding is the only way to stop the PDF library early.
    fn step(&mut self, count: usize) {
        self.steps = self.steps.saturating_add(count);
        if self.all_steps() > MOST_STEPS {
            resume_unwind(Box::new(()));
        }
    }

    fn check(&mut self, picture: &Stream) {
        let Some((width, height)) = dimensions(picture) else {
            return;
        };
        if ensure_size(width, height).is_err() || !has_harmless_data(picture) {
            self.has_large_picture = true;
            return;
        }
        self.step(width as usize * height as usize / PIXELS_PER_STEP);
    }

    /// Looks for pictures in something that is drawn as a part of something else.
    fn look_into(&mut self, key: u128, show: impl FnOnce(&mut Self)) {
        if let Some(steps) = self.known.get(&key) {
            return self.step(*steps);
        }
        // What draws itself never ends.
        self.known.insert(key, usize::MAX);
        let (text, last, steps) = (take(&mut self.text), self.last, self.all_steps());
        show(self);
        (self.text, self.last) = (text, last);
        self.known.insert(key, self.all_steps() - steps);
    }

    fn look_into_mask(&mut self, mask: Option<&SoftMask>) {
        if let Some(mask) = mask {
            self.look_into(mask.cache_key(), |viewer| mask.interpret(viewer));
        }
    }

    fn look_into_props(&mut self, props: &DrawProps) {
        self.look_into_mask(props.soft_mask.as_ref());
        if let Paint::Pattern(pattern) = &props.paint
            && let Pattern::Tiling(tiling) = &**pattern
        {
            self.look_into(tiling.cache_key(), |viewer| {
                tiling.interpret(viewer, Affine::IDENTITY);
            });
        }
    }

    fn add_gap(&mut self, start: Point, direction: Vec2, size: f64) {
        let Some((end, last_size)) = self.last else {
            return;
        };
        let size = size.max(last_size);
        let gap = start - end;
        let is_new_line = gap.cross(direction).abs() > size * LINE_GAP
            || gap.dot(direction) < -size * LINE_GAP;
        if is_new_line {
            self.text.push('\n');
        } else if gap.dot(direction) > size * WORD_GAP && !self.text.ends_with(' ') {
            self.text.push(' ');
        }
    }
}

impl<'a> Device<'a> for Viewer {
    fn draw_glyph_run(
        &mut self,
        run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        _: &DrawMode,
    ) {
        self.look_into_props(&props);
        self.step(run.glyphs().len());
        for glyph in run.glyphs() {
            let advance = match &**glyph {
                Glyph::Outline(outline) => outline.advance_width(),
                Glyph::Type3(drawn) => {
                    self.look_into(drawn.cache_key(), |viewer| {
                        drawn.interpret(
                            viewer,
                            props.transform,
                            glyph.transform(),
                            &props.paint,
                        );
                    });
                    drawn.advance_width()
                }
            };
            let text = match glyph.as_unicode() {
                Some(BfString::Char(character)) => character.to_string(),
                Some(BfString::String(text)) => text,
                None => continue,
            };

            let transform = props.transform * glyph.transform();
            let start = transform * Point::ZERO;
            let (across, down) = (Point::new(UNITS, 0.0), Point::new(0.0, -UNITS));
            let (whole, share) = match run.writing_mode() {
                WritingMode::Horizontal => {
                    (across, f64::from(advance.unwrap_or(0.0)) / UNITS)
                }
                WritingMode::Vertical => (down, 1.0),
            };
            let step = transform * whole - start;
            let size = step.hypot();
            if size > 0.0 && size.is_finite() {
                self.add_gap(start, step / size, size);
                self.last = Some((start + step * share, size));
            }
            self.text.push_str(&text);
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.look_into_mask(props.soft_mask.as_ref());
        let picture = match &image {
            Image::Stencil(stencil) => stencil.stream(),
            Image::Raster(raster) => raster.stream(),
        };
        self.step(1);
        self.check(picture);
        for mask in ["SMask", "Mask"] {
            if let Some(mask) = picture.dict().get::<Stream>(mask) {
                self.check(&mask);
            }
        }
    }

    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.step(path.elements().len());
        self.look_into_props(&props);
    }

    fn push_transparency_group(
        &mut self,
        _: f32,
        mask: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
        self.step(GROUP_STEPS);
        self.look_into_mask(mask.as_ref());
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.step(clip.path.elements().len());
    }

    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
