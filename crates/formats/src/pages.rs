// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::archive::Archive;
use crate::{Book, Content, pdf, volume};
use anyhow::{Context, Result, ensure};
use hayro::hayro_syntax::Pdf;
use image::{ImageFormat, ImageReader, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

const MAX_PIXELS: u64 = 50_000_000;
const COVER_WIDTH: u32 = 600;
/// The same as on Android, or the numbers of pages would differ.
const COMIC_PAGES: [&str; 7] = ["avif", "bmp", "gif", "jpeg", "jpg", "png", "webp"];

/// A book whose pages look the same everywhere. Pages count from 0.
pub struct Pages(pub(crate) Source);

pub(crate) enum Source {
    Pdf(Pdf),
    Comic(Archive, Vec<String>),
}

/// A position in a PDF or comic that means the same on every device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PagePosition {
    pub page: usize,
    pub pages: usize,
}

impl Pages {
    pub fn count(&self) -> usize {
        match &self.0 {
            Source::Pdf(pdf) => pdf.pages().len(),
            Source::Comic(_, names) => names.len(),
        }
    }

    /// Width and height, of a PDF in points and of a comic in pixels.
    pub fn size(&self, page: usize) -> Result<(f32, f32)> {
        match &self.0 {
            Source::Pdf(pdf) => pdf::size(pdf, page),
            Source::Comic(..) => {
                let (width, height) = dimensions(&self.picture(page)?)?;
                Ok((width as f32, height as f32))
            }
        }
    }

    /// Draws a page. Pictures of a comic are not made wider than they are.
    pub fn render(&self, page: usize, width: u32) -> Result<RgbaImage> {
        match &self.0 {
            Source::Pdf(pdf) => pdf::render(pdf, page, width),
            Source::Comic(..) => picture(&self.picture(page)?, width),
        }
    }

    /// The first page as a PNG, for a book without a cover.
    pub fn cover(&self) -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        let page = self.render(0, COVER_WIDTH)?;
        page.write_to(&mut bytes, ImageFormat::Png)?;
        Ok(bytes.into_inner())
    }

    /// Whether it makes sense to search. The pages of a comic are only pictures.
    pub fn has_text(&self) -> bool {
        matches!(self.0, Source::Pdf(_))
    }

    /// The text of a page, one line of it per line. Comics have none.
    pub fn text(&self, page: usize) -> Result<String> {
        match &self.0 {
            Source::Pdf(pdf) => pdf::text(pdf, page),
            Source::Comic(..) => Ok(String::new()),
        }
    }

    pub fn position(&self, page: usize) -> PagePosition {
        PagePosition {
            page,
            pages: self.count(),
        }
    }

    /// The page of a position, also if the file now has more or fewer pages.
    pub fn find(&self, position: &PagePosition) -> usize {
        let page = position.page.saturating_mul(self.count()) / position.pages.max(1);
        page.min(self.count() - 1)
    }

    fn picture(&self, page: usize) -> Result<Vec<u8>> {
        let Source::Comic(archive, names) = &self.0 else {
            unreachable!("only comics have pictures as pages")
        };
        archive.bytes(names.get(page).context("No such page")?)
    }
}

/// Decodes a picture or cover and makes it smaller if it is wider than `width`.
pub fn picture(bytes: &[u8], width: u32) -> Result<RgbaImage> {
    let (own_width, own_height) = dimensions(bytes)?;
    ensure_size(own_width, own_height)?;
    let image = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let image = image.decode()?;
    if own_width <= width {
        return Ok(image.into_rgba8());
    }
    let height = u64::from(own_height) * u64::from(width) / u64::from(own_width);
    Ok(image
        .thumbnail_exact(width.max(1), (height as u32).max(1))
        .into_rgba8())
}

fn dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let image = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    Ok(image.into_dimensions()?)
}

pub(crate) fn ensure_size(width: u32, height: u32) -> Result<()> {
    let pixels = u64::from(width) * u64::from(height);
    ensure!(pixels <= MAX_PIXELS, "The picture is too large");
    ensure!(pixels > 0, "The picture is empty");
    Ok(())
}

pub(crate) fn open_comic(archive: Archive) -> Result<Book> {
    let mut names: Vec<String> = archive
        .names()
        .filter(|name| is_comic_page(name))
        .map(Into::into)
        .collect();
    ensure!(!names.is_empty(), "Shelf cannot read this kind of file");
    names.sort_by_cached_key(|name| sort_key(name));

    let info = archive.names().find(|name| name.ends_with("ComicInfo.xml"));
    let info = info.and_then(|path| archive.document(&path).ok());
    let info = info.unwrap_or_default();
    Ok(Book {
        title: info.text_of("title"),
        author: info.text_of("writer"),
        language: info.text_of("languageiso"),
        cover: archive.bytes(&names[0]).ok(),
        series: info.text_of("series"),
        volume: volume(&info.text_of("number")),
        right_to_left: info.text_of("manga") == "YesAndRightToLeft",
        ..Book::new(Content::Pages(Pages(Source::Comic(archive, names))))
    })
}

fn is_comic_page(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    let extension = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    let is_hidden = path.starts_with("__MACOSX/") || name.starts_with('.');
    !is_hidden && COMIC_PAGES.contains(&extension.as_str())
}

/// Sorts page 10 after page 9.
fn sort_key(name: &str) -> String {
    let name = name.to_lowercase();
    let is_same_kind =
        |one: &u8, other: &u8| one.is_ascii_digit() == other.is_ascii_digit();
    let parts = name.as_bytes().chunk_by(is_same_kind);
    let pad = |part| match String::from_utf8_lossy(part) {
        part if part.starts_with(|it: char| it.is_ascii_digit()) => {
            format!("{part:0>20}")
        }
        part => part.into(),
    };
    parts.map(pad).collect()
}
