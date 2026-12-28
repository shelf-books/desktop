// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! A year of reading as one picture, to keep or to show to others.

use crate::{
    covers::{Covers, RATIO, pixels, swap_red_and_blue},
    places::label,
    statistics::figures,
    texts::TEXTS,
    theme::{Colors, FONT, SERIF},
};
use anyhow::Result;
use gpui::{DevicePixels, RenderImage, Rgba, SvgRenderer, SvgSize, size};
use image::{Frame, ImageFormat, imageops::replace};
use library::{Shelf, Statistics};
use std::{fmt::Write, path::Path, sync::Arc};

const WIDTH: f32 = 1080.0;
const MARGIN: f32 = 90.0;
const COVERS: usize = 5;
/// More would be asked for in vain without internet.
const COVERS_TRIED: usize = 12;
const COVER_WIDTH: f32 = 160.0;
const COVER_GAP: f32 = 25.0;
const BAR_HEIGHT: f32 = 130.0;
const LONGEST_NAME: usize = 38;

/// Always light, so it looks the same for everyone. Can take long.
pub fn draw(
    statistics: &Statistics,
    shelf: &Shelf,
    covers: Option<&Covers>,
    svg: &SvgRenderer,
) -> Result<Arc<RenderImage>> {
    let theme = Colors::Light.theme();
    let books = statistics.best(shelf).into_iter().take(COVERS_TRIED);
    let pictures = books.filter_map(|book| {
        let picture = covers?.load(&book.item, &book.language, COVER_WIDTH);
        pixels(&*picture.ok()?).ok()
    });
    let pictures: Vec<_> = pictures.take(COVERS).collect();

    let mut texts = String::new();
    let year = statistics.year.unwrap_or_default();
    add_text(
        &mut texts,
        [MARGIN, 120.0],
        (FONT, 34.0, theme.muted),
        TEXTS.year_in_review,
    );
    add_text(
        &mut texts,
        [MARGIN, 240.0],
        (SERIF, 130.0, theme.text),
        &year.to_string(),
    );
    for (place, (number, name)) in figures(statistics).into_iter().enumerate() {
        let left = MARGIN + place as f32 * (WIDTH - 2.0 * MARGIN) / 3.0;
        add_text(
            &mut texts,
            [left, 370.0],
            (SERIF, 72.0, theme.accent),
            &number,
        );
        add_text(&mut texts, [left, 415.0], (FONT, 26.0, theme.muted), name);
    }
    let mut bottom = 480.0;
    let covers_top = bottom;
    if !pictures.is_empty() {
        bottom += COVER_WIDTH * RATIO + 60.0;
    }

    let most = statistics.parts.iter().map(|it| it.finished).max();
    let most = most.unwrap_or(0).max(1) as f32;
    bottom += BAR_HEIGHT;
    let step = (WIDTH - 2.0 * MARGIN) / 12.0;
    for (place, part) in statistics.parts.iter().enumerate() {
        let left = MARGIN + place as f32 * step;
        let height = (part.finished as f32 / most * BAR_HEIGHT).max(3.0);
        let (top, width, color) = (bottom - height, step - 16.0, hex(theme.accent));
        write!(
            texts,
            r#"<rect x="{left}" y="{top}" width="{width}" height="{height}" rx="4"
                fill="{color}"/>"#
        )?;
        let month: String = TEXTS.months[place].chars().take(3).collect();
        let below = bottom + 34.0;
        add_text(&mut texts, [left, below], (FONT, 24.0, theme.muted), &month);
    }
    bottom += 60.0;

    for first in statistics.values[..3].iter().filter_map(|it| it.first()) {
        bottom += 64.0;
        let kind = TEXTS.kind(first.kind);
        let name = shortened(&label(first.kind, &first.label));
        add_text(
            &mut texts,
            [MARGIN, bottom],
            (FONT, 28.0, theme.muted),
            kind,
        );
        add_text(
            &mut texts,
            [330.0, bottom],
            (SERIF, 38.0, theme.text),
            &name,
        );
    }
    bottom += 90.0;
    add_text(
        &mut texts,
        [MARGIN, bottom],
        (SERIF, 34.0, theme.muted),
        "Shelf",
    );

    let (height, page) = (bottom + 60.0, hex(theme.page));
    let document = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height}">
            <rect width="100%" height="100%" fill="{page}"/>{texts}</svg>"#
    );
    let size = size(WIDTH, height).map(|it| DevicePixels(it as i32));
    let document = svg.parse_svg(document.as_bytes())?;
    let drawn = svg.render_parsed(&document, SvgSize::ExactSize(size))?;
    let mut drawn = pixels(&drawn)?;
    for (place, picture) in pictures.iter().enumerate() {
        let left = MARGIN + place as f32 * (COVER_WIDTH + COVER_GAP);
        replace(&mut drawn, picture, left as i64, covers_top as i64);
    }
    Ok(Arc::new(RenderImage::new([Frame::new(drawn)])))
}

pub fn save(picture: &RenderImage, path: &Path) -> Result<()> {
    let mut picture = pixels(picture)?;
    swap_red_and_blue(&mut picture);
    // The name can have another ending.
    Ok(picture.save_with_format(path, ImageFormat::Png)?)
}

fn hex(color: Rgba) -> String {
    format!("#{:08x}", u32::from(color))
}

fn shortened(name: &str) -> String {
    match name.chars().count() > LONGEST_NAME {
        true => name.chars().take(LONGEST_NAME).chain(['…']).collect(),
        false => name.into(),
    }
}

fn add_text(
    svg: &mut String,
    [left, bottom]: [f32; 2],
    (font, size, color): (&str, f32, Rgba),
    text: &str,
) {
    // XML allows neither of them, and a name from a file can have both.
    let is_allowed = |it: &char| !it.is_control() && !"\u{fffe}\u{ffff}".contains(*it);
    let text: String = text.chars().filter(is_allowed).collect();
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let text = text.replace('>', "&gt;");
    let color = hex(color);
    *svg += &format!(
        r#"<text x="{left}" y="{bottom}" font-family="'{font}'" font-size="{size}"
            fill="{color}">{text}</text>"#
    );
}
